//! The outgoing queue of one `/ws` socket, which the server owns (DSRV-WS-002): messages are counted in bytes of text from the
//! moment they are accepted until the socket has written them, so the count is what the peer has not yet taken. A message that
//! would take the count past the cap closes the socket for good (DSRV-WS-004).
use futures_util::{Sink, SinkExt};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// The bytes that may be queued for one `/ws` socket (DSRV-WS-004).
pub const QUEUE_CAP: usize = 16_777_216;

/// How long the close frame of an overflowed socket is given to leave before the connection is dropped.
const CLOSE_GRACE: Duration = Duration::from_secs(1);

/// What the writer hands the socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Text(String),
    Close { code: u16, reason: &'static str },
}

struct Inner {
    queue: VecDeque<String>,
    /// Bytes accepted and not yet written: the queue's, and the message being written.
    bytes: usize,
    closed: bool,
    overflowed: bool,
}

pub struct Outbox {
    cap: usize,
    inner: Mutex<Inner>,
    /// Woken by a new message or a close.
    wake: Notify,
    /// Woken by an overflow, which must interrupt a write that is stuck.
    overflow: Notify,
}

impl Outbox {
    pub fn new(cap: usize) -> Arc<Outbox> {
        Arc::new(Outbox {
            cap,
            inner: Mutex::new(Inner {
                queue: VecDeque::new(),
                bytes: 0,
                closed: false,
                overflowed: false,
            }),
            wake: Notify::new(),
            overflow: Notify::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues a message; false when the socket is closed, or when this message took the queue past the cap, which closes it and frees
    /// the queue.
    // @spec DSRV-WS-002, DSRV-WS-004, DSRV-WS-005
    pub fn send(&self, text: String) -> bool {
        let mut g = self.lock();
        if !self.admit(&mut g, text.len()) {
            return false;
        }
        g.queue.push_back(text);
        drop(g);
        self.wake.notify_one();
        true
    }

    /// Counts `len` bytes toward the cap without queueing them: what the feed holds back for the socket (the live events that land
    /// while its replay is read). False when the socket is closed or the hold took the count past the cap, which closes it.
    // @spec DSRV-WS-004
    pub fn hold(&self, len: usize) -> bool {
        let mut g = self.lock();
        self.admit(&mut g, len)
    }

    /// Stops counting `len` bytes that `hold` counted, because they are about to be queued or are dropped.
    pub fn release(&self, len: usize) {
        let mut g = self.lock();
        g.bytes = g.bytes.saturating_sub(len);
    }

    /// Adds `len` to the count, or closes the queue for good when that passes the cap.
    fn admit(&self, g: &mut Inner, len: usize) -> bool {
        if g.closed {
            return false;
        }
        if g.bytes + len > self.cap {
            g.closed = true;
            g.overflowed = true;
            g.queue.clear();
            g.bytes = 0;
            self.overflow.notify_waiters();
            self.wake.notify_waiters();
            return false;
        }
        g.bytes += len;
        true
    }

    /// Bytes of message text accepted for the socket and not yet written to it.
    pub fn queued_bytes(&self) -> usize {
        self.lock().bytes
    }

    pub fn is_open(&self) -> bool {
        !self.lock().closed
    }

    /// Whether the queue passed its cap, which closed it.
    pub fn is_overflowed(&self) -> bool {
        self.lock().overflowed
    }

    /// Closes the queue without a close frame: the socket ended or the server stopped.
    pub fn close(&self) {
        let mut g = self.lock();
        g.closed = true;
        g.queue.clear();
        g.bytes = 0;
        drop(g);
        self.wake.notify_waiters();
    }

    /// Takes every queued message as written (a test's stand-in for a peer that reads everything).
    pub fn drain(&self) -> Vec<String> {
        let mut g = self.lock();
        let all: Vec<String> = g.queue.drain(..).collect();
        g.bytes = 0;
        all
    }

    /// The next message to write, which stays counted until `written`.
    fn take(&self) -> Option<String> {
        self.lock().queue.pop_front()
    }

    fn written(&self, len: usize) {
        let mut g = self.lock();
        g.bytes = g.bytes.saturating_sub(len);
    }

    fn state(&self) -> (bool, bool) {
        let g = self.lock();
        (g.closed, g.overflowed)
    }

    async fn overflowed(&self) {
        loop {
            let n = self.overflow.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.is_overflowed() {
                return;
            }
            n.await;
        }
    }
}

/// Writes the queue to a socket until the queue is closed or the socket fails. A queue that overflowed ends with a close frame of
/// 1013 `try again later`, given a second to leave a peer that is not reading, and then the connection is dropped without waiting for
/// the peer's answer (DSRV-WS-004).
// @spec DSRV-WS-002, DSRV-WS-004
pub async fn run_writer<S>(mut sink: S, outbox: Arc<Outbox>)
where
    S: Sink<Frame> + Unpin,
{
    loop {
        let wake = outbox.wake.notified();
        tokio::pin!(wake);
        wake.as_mut().enable();
        if let Some(text) = outbox.take() {
            let len = text.len();
            let sent = tokio::select! {
                r = sink.send(Frame::Text(text)) => Some(r),
                () = outbox.overflowed() => None,
            };
            match sent {
                Some(Ok(())) => outbox.written(len),
                Some(Err(_)) => return,
                None => break,
            }
            continue;
        }
        let (closed, _) = outbox.state();
        if closed {
            break;
        }
        wake.await;
    }
    if outbox.is_overflowed() {
        let close = sink.send(Frame::Close {
            code: 1013,
            reason: "try again later",
        });
        let _ = tokio::time::timeout(CLOSE_GRACE, close).await;
    }
}
