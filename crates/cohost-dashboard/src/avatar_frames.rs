//! The avatar-frame read of the bus port: `Bus.tailAvatarFrames` of `packages/bus/src/index.ts` and `readAvatarFrames` of
//! `frames.ts` over `cohost-bus`'s raw stream read (DSRV-WS-013, DSRV-WS-020 to -024). The reads come from a small source the port's
//! reader implements and a test replaces, and the waits from the runtime's clock, which a test pauses.
use crate::bus::{BoxFut, FrameHandler, FrameStop};
use crate::events::Json;
use crate::relay::validate_frame;
use cohost_bus::transport::{Reader, StreamEntry};
use cohost_bus::{BusError, ErrorCode};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tracing::Dispatch;

/// Entries of one `XREAD` (BUS-AVF-007).
const COUNT: usize = 100;
/// How long one read waits for a frame (BUS-AVF-007).
const BLOCK_MS: u64 = 5000;
/// The bus's own retry delays (BUS-NAT-CONN-002).
const RETRY_BASE_MS: u64 = 250;
const RETRY_MAX_MS: u64 = 30_000;

/// `<prefix>:avatar.frames` (BUS-AVF-001).
pub fn stream_name(prefix: &str) -> String {
    format!("{prefix}:avatar.frames")
}

/// The reads one `tail_avatar_frames` call makes, on a reader of its own.
pub trait FrameReader: Send + Sync + 'static {
    /// A blocking read of up to `count` entries after `from_id` (`$` for the end of the stream), `None` when `block_ms` passed with
    /// nothing to read.
    fn read(
        &self,
        from_id: &str,
        count: usize,
        block_ms: u64,
    ) -> BoxFut<'_, Result<Option<Vec<StreamEntry>>, BusError>>;
    /// Ends a blocked read with `BUS_CLOSED`; calling it again does nothing.
    fn close(&self);
}

/// The port's reader of the avatar-frame stream: a `cohost-bus` reader with a connection of its own.
pub struct RedisFrameReader {
    reader: Reader,
    key: String,
}

impl RedisFrameReader {
    pub fn new(reader: Reader, prefix: &str) -> RedisFrameReader {
        RedisFrameReader {
            reader,
            key: stream_name(prefix),
        }
    }
}

impl FrameReader for RedisFrameReader {
    fn read(
        &self,
        from_id: &str,
        count: usize,
        block_ms: u64,
    ) -> BoxFut<'_, Result<Option<Vec<StreamEntry>>, BusError>> {
        let from = from_id.to_string();
        Box::pin(async move {
            self.reader
                .read_stream(&self.key, &from, count, block_ms)
                .await
        })
    }

    fn close(&self) {
        self.reader.close();
    }
}

/// The frame an entry holds, or `None` when it does not decode: `decodeAvatarFrame` reads the first `data` field as a Node `Buffer`
/// does (UTF-8 with U+FFFD for each invalid sequence), parses it as `JSON.parse` does and judges it by `AvatarFrameSchema`; the frame
/// it returns has the members in the schema's order (BUS-AVF-008).
// @spec DSRV-WS-020, DSRV-WS-022
pub fn decode_entry(entry: &StreamEntry) -> Option<Json> {
    let (_, data) = entry.fields.iter().find(|(name, _)| name == b"data")?;
    let raw = Json::parse(&String::from_utf8_lossy(data))?;
    validate_frame(&raw).ok()
}

/// `readAvatarFrames`: one read for the frames of the next entries that decode, or `None` when its 5 s block passed without one. A read
/// whose entries all fail to decode goes on from the id after the last of them for what is left of the block.
async fn read_frames(
    reader: &dyn FrameReader,
    from: &str,
) -> Result<Option<Vec<(String, Json)>>, BusError> {
    let end = Instant::now() + Duration::from_millis(BLOCK_MS);
    let mut cursor = from.to_string();
    loop {
        let left = end.saturating_duration_since(Instant::now()).as_millis();
        let block = u64::try_from(left).unwrap_or(BLOCK_MS).max(1);
        let Some(entries) = reader.read(&cursor, COUNT, block).await? else {
            return Ok(None);
        };
        let mut out = Vec::new();
        for entry in entries {
            cursor.clone_from(&entry.id);
            if let Some(frame) = decode_entry(&entry) {
                out.push((entry.id, frame));
            }
        }
        if !out.is_empty() {
            return Ok(Some(out));
        }
        if Instant::now() >= end {
            return Ok(None);
        }
    }
}

fn retry_delay(failures: u32) -> Duration {
    Duration::from_millis(
        RETRY_MAX_MS.min(RETRY_BASE_MS.saturating_mul(1u64 << (failures - 1).min(30))),
    )
}

/// Resolves when `stop` is set; never when its sender is dropped without it.
async fn stopped(rx: &mut watch::Receiver<bool>) {
    if rx.wait_for(|s| *s).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Closes the reader when dropped, so that it is closed however the task ends, a panic and a cut-short task included.
struct CloseOnDrop(Box<dyn Fn() + Send>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// The text of a panic's payload.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the handler panicked".to_string())
}

/// Follows the stream as `tailAvatarFrames` does, as a task on `runtime`: a read from `$`, then from the last id delivered; a failed
/// read is logged to `dispatch`, waited out and read again from `$`. The stop, and `port_closed` turning true (the bus port closed),
/// end it at once, a blocked read and a retry wait included, and close the reader. A handler that panics is logged as `handler failed`
/// and the loop goes on. The task is returned for a test to await.
// @spec DSRV-WS-013, DSRV-WS-020, DSRV-WS-021, DSRV-WS-022, DSRV-WS-023, DSRV-WS-024, DSRV-WS-025, DSRV-WS-027, DSRV-WS-028
pub fn tail(
    reader: Arc<dyn FrameReader>,
    handler: FrameHandler,
    runtime: &Handle,
    dispatch: Dispatch,
    mut port_closed: watch::Receiver<bool>,
) -> (FrameStop, JoinHandle<()>) {
    let (stop_tx, mut stop_rx) = watch::channel(false);
    let closed = Arc::new(AtomicBool::new(false));
    let close = {
        let (reader, closed) = (reader.clone(), closed.clone());
        move || {
            if !closed.swap(true, Ordering::SeqCst) {
                reader.close();
            }
        }
    };
    let task = {
        let guard = CloseOnDrop(Box::new(close.clone()));
        runtime.spawn(async move {
            let _guard = guard;
            let mut last = "$".to_string();
            let mut failures: u32 = 0;
            loop {
                let read = tokio::select! {
                    biased;
                    () = stopped(&mut stop_rx) => break,
                    () = stopped(&mut port_closed) => break,
                    r = read_frames(&*reader, &last) => r,
                };
                match read {
                    Err(err) => {
                        // A closed reader is the end of the loop (a stop, or the transport closed), never a failure to retry.
                        if err.code == ErrorCode::Closed || *stop_rx.borrow() {
                            break;
                        }
                        failures += 1;
                        let delay = retry_delay(failures);
                        tracing::dispatcher::with_default(&dispatch, || {
                            tracing::warn!(
                                err = %err,
                                delayMs = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                                failures = u64::from(failures),
                                "tailAvatarFrames read failed"
                            );
                        });
                        tokio::select! {
                            () = tokio::time::sleep(delay) => {}
                            () = stopped(&mut stop_rx) => break,
                            () = stopped(&mut port_closed) => break,
                        }
                        last = "$".to_string();
                    }
                    Ok(rows) => {
                        failures = 0;
                        let Some(rows) = rows else { continue };
                        let mut batch = Vec::with_capacity(rows.len());
                        for (id, frame) in rows {
                            last = id;
                            batch.push(frame);
                        }
                        // No frame arrives after the stop: Node's handler runs in the turn of the reply, before a stop can be called.
                        if *stop_rx.borrow() || *port_closed.borrow() {
                            break;
                        }
                        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| handler(batch))) {
                            let err = panic_text(&*payload);
                            tracing::dispatcher::with_default(&dispatch, || {
                                tracing::error!(err = %err, r#type = "avatar-frames", id = %last, "handler failed");
                            });
                        }
                    }
                }
            }
        })
    };
    let stop: FrameStop = Arc::new(move || {
        stop_tx.send_replace(true);
        close();
    });
    (stop, task)
}
