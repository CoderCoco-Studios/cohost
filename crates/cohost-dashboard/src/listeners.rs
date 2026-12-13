//! The two listeners over one handler, with their guards and timers: the full surface on `--host` and the LAN listener on all
//! interfaces (DASH-HOST-001 to -011, DASH-SRV-HTTP-009, DSRV-LAY-004, DSRV-HTTP-002, -005, DSRV-WS-003, and the 60 s header
//! limit of DSRV-HTTP-004).
use crate::embed::{AppHandler, AppRequest};
use crate::guards::{
    host_allowed, host_permitted, host_text, is_state_changing, lan_allows, origin_allowed,
    origin_text, parse_target, ws_origin_allowed,
};
use crate::routes::text;
use crate::ws::WsListener;
use axum::Router;
use axum::body::Body;
use axum::http::header::{
    CACHE_CONTROL, CONNECTION, CONTENT_LENGTH, HOST, LOCATION, TRANSFER_ENCODING, UPGRADE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request, Response, StatusCode, Version};
use cohost_control::config::is_loopback;
use hyper::body::{Body as _, Frame, Incoming, SizeHint};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use tower::ServiceExt;
use tracing::instrument::WithSubscriber;

/// How long each request phase may take (DSRV-HTTP-002, -004, -005). The limit of `header` binds the LAN listener only; `idle`
/// binds every listener; `tick` is how often the timers are checked, which is how late a limit can be enforced.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// A request's header block must arrive within this long of the connection (or the previous response) being ready for it.
    pub header: Duration,
    /// How long a request may take to arrive whole, body included, counted from its first byte; it binds the LAN listener alone
    /// (DSRV-HTTP-004).
    pub request: Duration,
    /// A connection kept alive after a response is closed when it has carried no byte for this long, counted from the last byte
    /// received (or the end of the response) until the next request's header block is whole.
    pub idle: Duration,
    pub tick: Duration,
    /// How long a connection that ends with a request body unread is read and discarded after its answer, so that the answer
    /// reaches a sender that is still sending (DSRV-HTTP-008). The discard ends at this time or at `linger_bytes`, whichever
    /// comes first, and the connection is then dropped.
    pub linger: Duration,
    /// How many bytes are discarded during `linger` at most.
    pub linger_bytes: usize,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            header: Duration::from_secs(60),
            request: Duration::from_secs(300),
            // Node's keep-alive timeout of 5 s, which its responses advertise, plus its 1 s buffer: the socket closes at 6 s.
            idle: Duration::from_secs(6),
            tick: Duration::from_secs(1),
            linger: Duration::from_secs(5),
            linger_bytes: 1024 * 1024,
        }
    }
}

pub struct ListenerOptions {
    /// The one handler both listeners serve (the LAN listener a restricted view of it).
    pub router: Router,
    /// The full-surface address (DASH-SRV-CTRL-003).
    pub bind: String,
    pub port: u16,
    pub lan_port: u16,
    /// The LAN listener's address; all interfaces when absent (tests pin loopback).
    pub lan_host: Option<String>,
    /// `dashboard.allowed_hosts`: names the non-loopback listeners accept in `Host` besides address literals and `localhost`.
    pub allowed_hosts: Vec<String>,
    pub timeouts: Timeouts,
}

/// Which listener of the server: its name in the log lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listener {
    FullSurface,
    Lan,
    ConfigRecovery,
    /// Setup mode's one listener (DSRV-START-025).
    Setup,
}

impl std::fmt::Display for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Listener::FullSurface => "full surface",
            Listener::Lan => "LAN",
            Listener::ConfigRecovery => "config recovery",
            Listener::Setup => "setup",
        })
    }
}

/// A listener that could not bind its address and port (DASH-HOST-003, DSRV-EMB-006).
#[derive(Clone, Debug)]
pub struct ListenError {
    /// The address and port as the log line names them.
    pub address: String,
    /// The port.
    pub port: u16,
    /// Which listener: `full surface`, `LAN`, `config recovery` or `setup`.
    pub label: Listener,
    /// The cause, as the operating system gave it.
    pub message: String,
}

impl std::fmt::Display for ListenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "dashboard cannot listen on {} ({}): {}",
            self.address, self.label, self.message
        )
    }
}

impl std::error::Error for ListenError {}

/// The number of LAN pages: open `/ws` and `/avatar/ws` sockets that came through the LAN listener (DSRV-LAY-002).
#[derive(Clone, Debug, Default)]
pub struct LanPages(Arc<AtomicUsize>);

/// One LAN page; it counts while it is held.
pub struct LanPage(LanPages);

impl LanPages {
    pub fn enter(&self) -> LanPage {
        self.0.fetch_add(1, Ordering::SeqCst);
        LanPage(self.clone())
    }

    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Drop for LanPage {
    fn drop(&mut self) {
        (self.0).0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Listeners {
    pub full_addr: SocketAddr,
    pub lan_addr: SocketAddr,
    pub lan_pages: LanPages,
    stop: watch::Sender<bool>,
    tasks: std::sync::Mutex<Vec<JoinHandle<()>>>,
}

impl Listeners {
    /// Stops accepting and closes every open connection, waiting for nothing else (DASH-SRV-HTTP-010).
    pub async fn stop(&self) {
        let _ = self.stop.send(true);
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(|e| e.into_inner()));
        // A caller that gives up on this wait (a bound that passed) drops the future: the tasks are aborted then, and an accept loop's
        // connections go with it, so nothing keeps serving once the stop has been abandoned (DSRV-PROC-015).
        let mut tasks = AbortOnDrop(tasks);
        for t in &mut tasks.0 {
            let _ = t.await;
        }
    }
}

/// Aborts the tasks it holds when it is dropped; a task that has ended is unaffected.
struct AbortOnDrop(Vec<JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for t in &self.0 {
            t.abort();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The full surface; `loopback` says whether it is bound to a loopback address.
    Full {
        loopback: bool,
    },
    Lan,
    /// Config recovery mode's one listener (DSRV-RCV-003): the full surface's Host rule, an upgrade request served as an ordinary
    /// one, and the request limits of the LAN listener (DSRV-HTTP-004). Setup mode's listener is of this kind too (DSRV-SETUP-001),
    /// `setup` saying which of the two handlers answers a failed request.
    Recovery {
        loopback: bool,
        setup: bool,
    },
}

struct Shared {
    kind: Kind,
    lan_pages: LanPages,
    router: Router,
    allowed_hosts: Vec<String>,
    timeouts: Timeouts,
    /// The caller's handler for the paths under `/app/`; never set on the LAN listener (DSRV-EMB-005).
    app: Option<AppHandler>,
}

// ------------------------------------------------------------------------------------------------------------ connections

/// Where a connection is in its life, as far as the timers need: waiting for a request's header block, or past it.
struct Phase {
    /// When the connection began waiting for a request: its accept, or the end of the previous response.
    awaiting_since: Instant,
    /// When the last byte of the awaited request arrived, or the response ended if none has.
    last_byte: Instant,
    /// Whether the awaited request's header block has been read (the handler has been called for it).
    headers_done: bool,
    /// Whether a response has been sent on this connection.
    after_response: bool,
    /// When the first byte of the awaited request arrived.
    request_started: Option<Instant>,
    /// Whether the awaited request has arrived whole: its header block and all of its body.
    request_done: bool,
    /// Whether the handler has answered the awaited request, so the response's head is on its way to the client.
    response_started: bool,
    /// Whether the connection became a WebSocket: no timer applies to it from then on (DSRV-WS-007).
    upgraded: bool,
}

/// The awaited request's body, kept where the connection can reach it after the handler has answered without reading it.
type Slot = Arc<Mutex<Option<Incoming>>>;

struct ConnState {
    phase: Mutex<Phase>,
    body: Mutex<Option<Slot>>,
}

enum Verdict {
    Wait,
    /// Close without a word: the connection idled after a response, whether or not part of a request had arrived (DSRV-HTTP-005).
    Close,
    /// Answer 408 and close: a header block that did not arrive in time (DSRV-HTTP-004).
    TimedOut,
}

impl ConnState {
    fn new() -> Self {
        ConnState {
            phase: Mutex::new(Phase {
                awaiting_since: Instant::now(),
                last_byte: Instant::now(),
                headers_done: false,
                after_response: false,
                request_started: None,
                request_done: false,
                response_started: false,
                upgraded: false,
            }),
            body: Mutex::new(None),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Phase> {
        self.phase.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The handler wrapped the awaited request's body.
    fn keep_body(&self, slot: Slot) {
        *self.body.lock().unwrap_or_else(|e| e.into_inner()) = Some(slot);
    }

    fn take_body(&self) -> Option<Slot> {
        self.body.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Whether the awaited request's body has arrived whole when the handler has answered: it was read, or it is read now, which
    /// takes only what the connection already holds. A body still on its way is not waited for.
    async fn body_complete(&self, slot: Option<Slot>) -> bool {
        if self.lock().request_done {
            return true;
        }
        let Some(slot) = slot else { return true };
        let drained = tokio::time::timeout(BODY_DRAIN, drain(&slot))
            .await
            .unwrap_or(false);
        if drained {
            self.request_done();
        }
        drained
    }

    fn on_read(&self) {
        let mut p = self.lock();
        if !p.headers_done {
            p.last_byte = Instant::now();
        }
        if p.request_started.is_none() {
            p.request_started = Some(Instant::now());
        }
    }

    /// The awaited request's body has been read to its end (or it had none).
    fn request_done(&self) {
        self.lock().request_done = true;
    }

    fn headers_done(&self) {
        self.lock().headers_done = true;
    }

    fn upgraded(&self) {
        self.lock().upgraded = true;
    }

    fn response_done(&self) {
        let mut p = self.lock();
        let upgraded = p.upgraded;
        *p = Phase {
            awaiting_since: Instant::now(),
            last_byte: Instant::now(),
            headers_done: false,
            after_response: true,
            request_started: None,
            request_done: false,
            response_started: false,
            upgraded,
        };
    }

    fn response_started(&self) {
        self.lock().response_started = true;
    }

    fn check(&self, t: &Timeouts, limits: bool) -> Verdict {
        let p = self.lock();
        if p.upgraded {
            return Verdict::Wait;
        }
        if p.headers_done {
            // The request limit: the whole request, body included, within `request` of its first byte (DSRV-HTTP-004).
            let late = limits
                && !p.request_done
                && p.request_started.is_some_and(|s| s.elapsed() >= t.request);
            // Node answers 408 only while no header has been sent; after that it just destroys the socket.
            return if late && p.response_started {
                Verdict::Close
            } else if late {
                Verdict::TimedOut
            } else {
                Verdict::Wait
            };
        }
        let waited = p.awaiting_since.elapsed();
        if p.after_response && p.last_byte.elapsed() >= t.idle {
            return Verdict::Close;
        }
        if limits && waited >= t.header {
            return Verdict::TimedOut;
        }
        Verdict::Wait
    }
}

/// A socket the timers can watch: reads note that a byte arrived, and the stream stays reachable so a 408 can be written to it
/// while the HTTP connection is idle in a read.
struct Watched {
    stream: Arc<TcpStream>,
    state: Arc<ConnState>,
}

impl AsyncRead for Watched {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            ready!(self.stream.poll_read_ready(cx))?;
            match self.stream.try_read(buf.initialize_unfilled()) {
                Ok(n) => {
                    buf.advance(n);
                    if n > 0 {
                        self.state.on_read();
                    }
                    return Poll::Ready(Ok(()));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
    }
}

impl AsyncWrite for Watched {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        loop {
            ready!(self.stream.poll_write_ready(cx))?;
            match self.stream.try_write(buf) {
                Ok(n) => return Poll::Ready(Ok(n)),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        // SAFETY: `shutdown` on a descriptor this struct keeps open; it only ends the write half.
        let r = unsafe { libc::shutdown(self.stream.as_raw_fd(), libc::SHUT_WR) };
        Poll::Ready(if r == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        })
    }
}

/// A request body that tells the connection when it has been read to its end.
struct Tracked {
    inner: Slot,
    state: Arc<ConnState>,
}

impl Tracked {
    fn new(inner: Incoming, state: Arc<ConnState>) -> Self {
        if inner.is_end_stream() {
            state.request_done();
        }
        let inner = Arc::new(Mutex::new(Some(inner)));
        state.keep_body(inner.clone());
        Tracked { inner, state }
    }

    fn body(&self) -> std::sync::MutexGuard<'_, Option<Incoming>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl hyper::body::Body for Tracked {
    type Data = <Incoming as hyper::body::Body>::Data;
    type Error = <Incoming as hyper::body::Body>::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let mut body = self.body();
        let Some(inner) = body.as_mut() else {
            return Poll::Ready(None);
        };
        let polled = Pin::new(&mut *inner).poll_frame(cx);
        if matches!(polled, Poll::Ready(None)) || inner.is_end_stream() {
            self.state.request_done();
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.body().as_ref().is_none_or(|b| b.is_end_stream())
    }

    fn size_hint(&self) -> SizeHint {
        self.body()
            .as_ref()
            .map_or_else(|| SizeHint::with_exact(0), |b| b.size_hint())
    }
}

/// How long a refused request's body is given to arrive whole, when the connection holds it already or is about to (a small body
/// sent with its header block): past that the body is still on its way and the connection is closed after the answer.
const BODY_DRAIN: Duration = Duration::from_millis(100);

/// Reads a request body to its end; false when it fails.
async fn drain(slot: &Slot) -> bool {
    std::future::poll_fn(|cx| {
        let mut body = slot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(inner) = body.as_mut() else {
            return Poll::Ready(true);
        };
        loop {
            match Pin::new(&mut *inner).poll_frame(cx) {
                Poll::Ready(None) => return Poll::Ready(true),
                Poll::Ready(Some(Err(_))) => return Poll::Ready(false),
                Poll::Ready(Some(Ok(_))) => {}
                Poll::Pending => return Poll::Pending,
            }
        }
    })
    .await
}

/// A response body that tells the connection when it has been sent, or dropped with the connection.
struct Sent {
    inner: Body,
    state: Arc<ConnState>,
}

impl hyper::body::Body for Sent {
    type Data = <Body as hyper::body::Body>::Data;
    type Error = <Body as hyper::body::Body>::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        Pin::new(&mut self.inner).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Sent {
    fn drop(&mut self) {
        self.state.response_done();
    }
}

const KEEP_ALIVE: HeaderName = HeaderName::from_static("keep-alive");
/// The keep-alive timeout Node's responses advertise (its `keepAliveTimeout` of 5 s); the connection closes 1 s later
/// (`Timeouts::idle`).
const KEEP_ALIVE_VALUE: HeaderValue = HeaderValue::from_static("timeout=5");

/// Whether the connection stays open after the answer to this request, as Node decides it from the request: HTTP/1.1 unless
/// `Connection` names `close`, HTTP/1.0 only when it names `keep-alive`.
fn keeps_alive(req: &Request<Incoming>) -> bool {
    let names = |token: &[u8]| {
        req.headers().get_all(CONNECTION).iter().any(|v| {
            v.as_bytes()
                .split(|b| *b == b',')
                .any(|t| t.trim_ascii().eq_ignore_ascii_case(token))
        })
    };
    match req.version() {
        Version::HTTP_11 => !names(b"close"),
        Version::HTTP_10 => names(b"keep-alive"),
        _ => false,
    }
}

const REQUEST_TIMEOUT: &[u8] =
    b"HTTP/1.1 408 Request Timeout\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";

// @spec DSRV-HTTP-002, DSRV-HTTP-004, DSRV-HTTP-005, DSRV-HTTP-007, DSRV-HTTP-008, DSRV-HTTP-009
// DSRV-HTTP-004: the 60 s header limit and the 300 s request limit, on the LAN listener and config recovery mode's.
async fn serve_connection(stream: TcpStream, shared: Arc<Shared>) {
    // The socket's two addresses, read once from the accepted connection and attached to each of its requests (DSRV-OWN-002).
    let peer = crate::access::PeerSocket {
        remote: stream.peer_addr().ok(),
        local: stream.local_addr().ok(),
        lan: shared.kind == Kind::Lan,
    };
    let stream = Arc::new(stream);
    let state = Arc::new(ConnState::new());
    let io = TokioIo::new(Watched {
        stream: stream.clone(),
        state: state.clone(),
    });
    let svc = {
        let (shared, state) = (shared.clone(), state.clone());
        service_fn(move |req: Request<Incoming>| {
            let (shared, state) = (shared.clone(), state.clone());
            async move {
                state.headers_done();
                let kept_alive = keeps_alive(&req);
                let mut resp = handle(&shared, &state, peer, req).await;
                let body = state.take_body();
                // An answer written without reading the request's body (a gate refusal, a refusal before the body is read) leaves a
                // body that has not arrived whole to end the connection, and the answer says so (DSRV-HTTP-009); a body that has is
                // read and the connection is kept.
                let mut kept_alive = kept_alive;
                if kept_alive
                    && !resp.headers().contains_key(CONNECTION)
                    && !state.body_complete(body).await
                {
                    resp.headers_mut()
                        .insert(CONNECTION, HeaderValue::from_static("close"));
                    kept_alive = false;
                }
                state.response_started();
                if resp.status() == StatusCode::SWITCHING_PROTOCOLS {
                    state.upgraded();
                }
                if kept_alive && !resp.headers().contains_key(CONNECTION) {
                    resp.headers_mut().insert(KEEP_ALIVE, KEEP_ALIVE_VALUE);
                }
                Ok::<_, Infallible>(resp.map(|inner| Sent { inner, state }))
            }
        })
    };
    // The header and request limits bind the LAN listener and config recovery mode's; a full surface that sets none lets an upload idle
    // for 30 s end by its own rule (DSRV-HTTP-002).
    let limits = matches!(shared.kind, Kind::Lan | Kind::Recovery { .. });
    let verdict = {
        let conn = http1::Builder::new()
            .max_header_size(MAX_HEAD)
            .serve_connection(io, svc)
            .with_upgrades();
        tokio::pin!(conn);
        let mut tick = tokio::time::interval(shared.timeouts.tick);
        loop {
            tokio::select! {
                _ = &mut conn => break Verdict::Wait,
                _ = tick.tick() => match state.check(&shared.timeouts, limits) {
                    Verdict::Wait => {}
                    v => break v,
                },
            }
        }
        // The connection is dropped here, leaving this function the stream's one owner.
    };
    if let Verdict::TimedOut = verdict {
        let _ = stream.try_write(REQUEST_TIMEOUT);
    }
    if let (Verdict::TimedOut | Verdict::Wait, Ok(s)) = (verdict, Arc::try_unwrap(stream)) {
        linger(s, shared.timeouts.linger, shared.timeouts.linger_bytes).await;
    }
}

/// Lets the 408, or the 413 or the refusal of a request whose body is unread (DSRV-HTTP-008, DSRV-HTTP-009), reach a client that is
/// still sending, instead of resetting the connection under it: the write side is shut down, what the client sends is read and
/// discarded until `time` has passed or `bytes` have been discarded, whichever comes first, and the socket is dropped. A connection
/// its peer closed has nothing to read, so this ends at once.
async fn linger(mut s: TcpStream, time: Duration, bytes: usize) {
    let _ = s.shutdown().await;
    let mut sink = [0u8; 4096];
    let mut discarded = 0usize;
    let _ = tokio::time::timeout(time, async {
        while let Ok(n) = s.read(&mut sink).await {
            discarded = discarded.saturating_add(n);
            if n == 0 || discarded >= bytes {
                break;
            }
        }
    })
    .await;
}

// ----------------------------------------------------------------------------------------------------------------- guards

fn forbidden() -> Response<Body> {
    text(StatusCode::FORBIDDEN, "forbidden")
}

/// The answer to an HTTP/1.1 request that has no `Host` header: 400, no body, the connection closed (DASH-HOST-011).
fn missing_host() -> Response<Body> {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = StatusCode::BAD_REQUEST;
    r.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    r
}

/// A refused upgrade: the status, no body, and the connection closed (DSRV-WS-003).
fn refuse_upgrade(status: StatusCode) -> Response<Body> {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    r.headers_mut()
        .insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    r
}

/// A request that asks for an upgrade: it carries an `Upgrade` header and a `Connection` header that names `upgrade`.
pub(crate) fn is_upgrade(h: &HeaderMap) -> bool {
    h.contains_key(UPGRADE)
        && h.get_all(CONNECTION).iter().any(|v| {
            v.as_bytes()
                .split(|b| *b == b',')
                .any(|t| t.trim_ascii().eq_ignore_ascii_case(b"upgrade"))
        })
}

impl Shared {
    /// The Host rule of the listener: loopback names only on a full surface bound to loopback, otherwise the rule of every
    /// listener other machines can reach (DASH-HOST-004, DASH-HOST-009).
    fn host_ok(&self, host: Option<&str>) -> bool {
        match self.kind {
            Kind::Full { loopback: true } | Kind::Recovery { loopback: true, .. } => {
                host_allowed(host)
            }
            _ => host_permitted(host, &self.allowed_hosts),
        }
    }
}

/// Whether a normalised request path (DASH-SRV-HTTP-019) begins `/app/`: the paths of the caller's handler. `/app` alone, `/APP/x`, a
/// path that normalises out of `/app/` (`/app/../x`, `/app/%2e%2e/x`) and `/%61pp/x` (the URL standard decodes no octet of a path) do not.
pub(crate) fn is_app_path(path: &str) -> bool {
    path.starts_with("/app/")
}

/// Gives a request under `/app/` to the caller's handler, outside the routes and so outside the token gate (DASH-SRV-CTRL-011), or
/// answers it 404 when the caller supplied none. The body is read up to the one cap of the request reader before the handler is
/// called; the listener's timers watch it as they watch any body.
// @spec DSRV-EMB-003, DSRV-EMB-004, DSRV-EMB-012, DSRV-EMB-013, DSRV-EMB-019, DSRV-EMB-021, DSRV-EMB-022
async fn serve_app(
    app: Option<&AppHandler>,
    kind: Kind,
    req: Request<Body>,
    target: crate::guards::Target,
) -> Response<Body> {
    let Some(app) = app else {
        return text(StatusCode::NOT_FOUND, "not found");
    };
    // A failure is answered as any failed request of the mode is: the 500 with its text, or in config recovery mode and in setup mode
    // the 500 with the generic detail and the error in the log alone (DASH-HOST-RCV-010).
    let finish = |path: &str, r| match kind {
        Kind::Recovery { setup: true, .. } => crate::setup::finish(path, r),
        Kind::Recovery { setup: false, .. } => crate::recovery::finish(path, r),
        Kind::Full { .. } | Kind::Lan => crate::routes::finish(path, r),
    };
    let (parts, body) = req.into_parts();
    let read = match crate::body::read_body(&parts.headers, body, crate::body::BODY_LIMIT).await {
        Ok(r) => r,
        Err(e) => return finish(&target.path, Err(e)),
    };
    if read.too_large {
        return crate::body::too_large();
    }
    let request = AppRequest {
        method: parts.method,
        path: target.path.clone(),
        query: target.search,
        headers: parts.headers,
        body: read.data,
    };
    // The handler runs on a task of its own, to its end, as a route's work does; it is called under no lock.
    let handler = app.clone();
    let result = crate::routes::to_the_end(async move { Ok(handler(request).await) }).await;
    finish(
        &target.path,
        result.and_then(|a| {
            if a.status.is_informational() {
                return Err(crate::routes::Fail::Error(format!(
                    "Error: the handler for /app/ answered the informational status {}",
                    a.status.as_u16()
                )));
            }
            let mut r = Response::new(Body::from(a.body));
            *r.status_mut() = a.status;
            *r.headers_mut() = a.headers;
            // The server frames the answer and applies its own connection rules.
            for name in [CONTENT_LENGTH, TRANSFER_ENCODING, CONNECTION, UPGRADE] {
                r.headers_mut().remove(name);
            }
            r.headers_mut().remove("keep-alive");
            Ok(r)
        }),
    )
}

// @spec DASH-HOST-001, DASH-HOST-002, DASH-HOST-004, DASH-HOST-005, DASH-HOST-008, DASH-HOST-009, DASH-HOST-010, DASH-HOST-011, DASH-SRV-HTTP-019, DSRV-LAY-004, DSRV-WS-003, DSRV-EMB-011, DSRV-OWN-002
async fn handle(
    shared: &Shared,
    state: &Arc<ConnState>,
    peer: crate::access::PeerSocket,
    req: Request<Incoming>,
) -> Response<Body> {
    let host = host_text(req.headers());
    let origin = origin_text(req.headers());
    let target = req.uri().to_string();
    let mut app_path = None;
    let under_app = parse_target(&target).is_some_and(|t| is_app_path(&t.path));
    // Config recovery mode's server has no upgrade handler, so an upgrade request is an ordinary one there (DSRV-RCV-003), except under
    // `/app/`, which no upgrade request reaches the handler of: it is answered as the full surface answers an upgrade off `/ws`
    // (DSRV-EMB-020).
    if is_upgrade(req.headers()) && (!matches!(shared.kind, Kind::Recovery { .. }) || under_app) {
        // The Host and Origin guards come first, so a refused upgrade is a 403 whatever the path (DASH-AV-AVR-002).
        let origin_ok = ws_origin_allowed(origin.as_deref(), host.as_deref());
        if !shared.host_ok(host.as_deref()) || !origin_ok {
            return refuse_upgrade(StatusCode::FORBIDDEN);
        }
        let path = parse_target(&target).map(|t| t.path).unwrap_or_default();
        if path != "/ws" && path != "/avatar/ws" {
            return refuse_upgrade(StatusCode::BAD_REQUEST);
        }
    } else {
        // An HTTP/1.1 request must name its host: the HTTP layer answers 400 before any rule below (DASH-HOST-011).
        if req.version() == Version::HTTP_11 && !req.headers().contains_key(HOST) {
            return missing_host();
        }
        if !shared.host_ok(host.as_deref()) {
            return forbidden();
        }
        let method = req.method().as_str();
        // A request whose path begins `/app/` is the caller's, on a listener that can give it to a handler: with a handler it meets no
        // Origin rule of the server's (DSRV-EMB-012); with none it is judged as any path and then answered 404 (DSRV-EMB-004). The LAN
        // listener keeps its rules for it, as for any path outside its allow-list (DSRV-EMB-005).
        app_path = (shared.kind != Kind::Lan && under_app)
            .then(|| parse_target(&target))
            .flatten();
        if (app_path.is_none() || shared.app.is_none())
            && is_state_changing(method)
            && origin
                .as_deref()
                .is_some_and(|o| !origin_allowed(o, host.as_deref()))
        {
            return forbidden();
        }
        if shared.kind == Kind::Lan {
            let parsed = parse_target(&target);
            let path = parsed.as_ref().map_or("", |t| t.path.as_str());
            if !lan_allows(method, path) {
                return text(StatusCode::NOT_FOUND, "not found");
            }
            // The LAN listener has no controls, so the full app shell would load and fail on every call: `/` without `sink` is
            // the sink view.
            if method == "GET" && path == "/" && parsed.as_ref().is_some_and(|t| !t.has_sink) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FOUND;
                r.headers_mut()
                    .insert(LOCATION, HeaderValue::from_static("/?sink=1"));
                r.headers_mut()
                    .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                return r;
            }
        }
    }
    let mut req = req.map(|b| Body::new(Tracked::new(b, state.clone())));
    if let Some(t) = app_path {
        return serve_app(shared.app.as_ref(), shared.kind, req, t).await;
    }
    // What the `/ws` socket needs to know of the listener it arrived on (DASH-SET-FEED-011, DSRV-LAY-002).
    req.extensions_mut().insert(WsListener {
        redact: !matches!(shared.kind, Kind::Full { loopback: true }),
        lan: (shared.kind == Kind::Lan).then(|| shared.lan_pages.clone()),
    });
    // Where the relay's `/avatar/ws` socket came from (DASH-AV-AVR-003, DASH-AV-AVR-015, DASH-AV-AVR-032).
    req.extensions_mut().insert(crate::relay_ws::Peer {
        listener: if shared.kind == Kind::Lan {
            crate::relay::Listener::Lan
        } else {
            crate::relay::Listener::Full
        },
        address: peer.remote.map(|a| a.ip().to_string()),
    });
    // The addresses of the socket the request arrived on, from which alone a local peer is judged (DSRV-OWN-002).
    req.extensions_mut().insert(peer);
    match shared.router.clone().oneshot(req).await {
        Ok(r) => r,
        Err(never) => match never {},
    }
}

// --------------------------------------------------------------------------------------------------------------- listening

/// Binds `host` (all interfaces when absent) and `port`.
async fn bind(host: Option<&str>, port: u16, label: Listener) -> Result<TcpListener, ListenError> {
    let address = format!("{}:{port}", host.unwrap_or("0.0.0.0"));
    let fail = |message: String| ListenError {
        address: address.clone(),
        port,
        label,
        message,
    };
    match host {
        Some(h) => {
            let addr = tokio::net::lookup_host((h, port))
                .await
                .map_err(|e| fail(e.to_string()))?
                .next()
                .ok_or_else(|| fail(format!("{h} resolves to no address")))?;
            TcpListener::bind(addr)
                .await
                .map_err(|e| fail(e.to_string()))
        }
        None => match TcpListener::bind(("::", port)).await {
            Ok(l) => Ok(l),
            Err(_) => TcpListener::bind(("0.0.0.0", port))
                .await
                .map_err(|e| fail(e.to_string())),
        },
    }
}

/// The most bytes a request's line, header lines and closing blank line may be together, on every listener: 16 KiB, the order of Node's
/// `maxHeaderSize` (DSRV-HTTP-006). Past it hyper answers 431 and closes the connection, so that a client holding many connections open
/// makes the server buffer tens of KiB for each and not the 408 KiB of hyper's default. Neither this server nor Node caps the number of
/// connections.
const MAX_HEAD: usize = 16 * 1024;

/// How long the accept loop waits after an accept fails.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

async fn accept_loop(listener: TcpListener, shared: Arc<Shared>, mut stop: watch::Receiver<bool>) {
    let mut conns = JoinSet::new();
    // Each connection logs where the listener does: a spawned task does not inherit its parent's `tracing` dispatcher.
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    loop {
        tokio::select! {
            _ = stop.changed() => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        conns.spawn(
                            serve_connection(stream, shared.clone()).with_subscriber(dispatch.clone()),
                        );
                    }
                    // A failed accept (out of descriptors, say) is retried after a pause, so it cannot spin the loop.
                    Err(_) => tokio::time::sleep(ACCEPT_BACKOFF).await,
                }
            }
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
    drop(listener);
    conns.shutdown().await;
}

/// Starts the full-surface listener and the LAN listener over one shared handler. Resolves once both listen. Both are attempted
/// whatever the first one's result; each that cannot bind is an error naming its address, port and cause, in the order full surface,
/// LAN, and the one that did bind is closed (DASH-HOST-003, DASH-SRV-HTTP-009, DSRV-EMB-006, DSRV-EMB-016, DSRV-EMB-017).
// @spec DASH-HOST-001, DASH-HOST-003, DASH-SRV-HTTP-009, DSRV-LAY-002, DSRV-LAY-004, DSRV-EMB-006, DSRV-EMB-016, DSRV-EMB-017
pub async fn start_listeners(o: ListenerOptions) -> Result<Listeners, Vec<ListenError>> {
    start_listeners_with_app(o, None).await
}

/// `start_listeners` with the caller's handler for the paths under `/app/` on the full-surface listener (DSRV-EMB-003 to
/// DSRV-EMB-005); the LAN listener never gets it.
pub async fn start_listeners_with_app(
    o: ListenerOptions,
    app: Option<AppHandler>,
) -> Result<Listeners, Vec<ListenError>> {
    let loopback = is_loopback(&o.bind);
    let full = bind(Some(&o.bind), o.port, Listener::FullSurface).await;
    let lan = bind(o.lan_host.as_deref(), o.lan_port, Listener::Lan).await;
    let (full, lan) = match (full, lan) {
        (Ok(full), Ok(lan)) => (full, lan),
        // The listener that bound, if one did, is dropped here: its port is released.
        (full, lan) => return Err(full.err().into_iter().chain(lan.err()).collect()),
    };
    let io_err = |address: &str, port: u16, label, e: io::Error| {
        vec![ListenError {
            address: address.to_string(),
            port,
            label,
            message: e.to_string(),
        }]
    };
    let full_addr = full
        .local_addr()
        .map_err(|e| io_err(&o.bind, o.port, Listener::FullSurface, e))?;
    let lan_addr = lan.local_addr().map_err(|e| {
        io_err(
            o.lan_host.as_deref().unwrap_or("0.0.0.0"),
            o.lan_port,
            Listener::Lan,
            e,
        )
    })?;
    let lan_pages = LanPages::default();
    let shared = |kind| {
        Arc::new(Shared {
            app: (kind != Kind::Lan).then(|| app.clone()).flatten(),
            kind,
            lan_pages: lan_pages.clone(),
            router: o.router.clone(),
            allowed_hosts: o.allowed_hosts.clone(),
            timeouts: o.timeouts,
        })
    };
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let (stop, rx) = watch::channel(false);
    let tasks = vec![
        tokio::spawn(
            accept_loop(full, shared(Kind::Full { loopback }), rx.clone())
                .with_subscriber(dispatch.clone()),
        ),
        tokio::spawn(accept_loop(lan, shared(Kind::Lan), rx).with_subscriber(dispatch)),
    ];
    Ok(Listeners {
        full_addr,
        lan_addr,
        lan_pages,
        stop,
        tasks: std::sync::Mutex::new(tasks),
    })
}

/// What config recovery mode's listener, or setup mode's, serves and where (DSRV-RCV-003).
pub struct RecoveryListenerOptions {
    /// The handler's router (`recovery::Recovery::router`, `setup::Setup::router`).
    pub router: Router,
    /// The full-surface address (DASH-SRV-CTRL-003).
    pub bind: String,
    /// The port from the stored `dashboard` section or the schema default (`recovery::recovery_address`).
    pub port: u16,
    /// The allowed host names from the same place.
    pub allowed_hosts: Vec<String>,
    pub timeouts: Timeouts,
}

/// The one listener of config recovery mode or of setup mode.
pub struct RecoveryListener {
    pub addr: SocketAddr,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl RecoveryListener {
    /// Stops accepting and closes every open connection, waiting for nothing else.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

/// Binds config recovery mode's listener and serves its handler: one full-surface listener, no LAN listener, no feed. A port that
/// cannot be bound is an error naming its address and port (DASH-HOST-RCV-002).
// @spec DASH-HOST-RCV-001, DASH-HOST-RCV-002, DASH-HOST-RCV-003, DSRV-RCV-003
pub async fn start_recovery_listener(
    o: RecoveryListenerOptions,
) -> Result<RecoveryListener, ListenError> {
    start_recovery_listener_with_app(o, None).await
}

/// `start_recovery_listener` with the caller's handler for the paths under `/app/` (DSRV-EMB-013).
pub async fn start_recovery_listener_with_app(
    o: RecoveryListenerOptions,
    app: Option<AppHandler>,
) -> Result<RecoveryListener, ListenError> {
    start_one_listener(o, app, Listener::ConfigRecovery).await
}

/// Binds setup mode's listener and serves its handler (`setup::Setup::router`): the listener kind of config recovery mode
/// (DSRV-RCV-003), named `setup` in the error of a port that cannot be bound (DSRV-START-025), with the caller's handler for the paths
/// under `/app/` (DSRV-EMB-026).
// @spec DSRV-SETUP-001, DSRV-START-025, DSRV-EMB-026, DASH-HOST-SETUP-001, DASH-HOST-SETUP-002
pub async fn start_setup_listener(
    o: RecoveryListenerOptions,
    app: Option<AppHandler>,
) -> Result<RecoveryListener, ListenError> {
    start_one_listener(o, app, Listener::Setup).await
}

async fn start_one_listener(
    o: RecoveryListenerOptions,
    app: Option<AppHandler>,
    label: Listener,
) -> Result<RecoveryListener, ListenError> {
    let loopback = is_loopback(&o.bind);
    let listener = bind(Some(&o.bind), o.port, label).await?;
    let addr = listener.local_addr().map_err(|e| ListenError {
        address: o.bind.clone(),
        port: o.port,
        label,
        message: e.to_string(),
    })?;
    let shared = Arc::new(Shared {
        app,
        kind: Kind::Recovery {
            loopback,
            setup: label == Listener::Setup,
        },
        lan_pages: LanPages::default(),
        router: o.router,
        allowed_hosts: o.allowed_hosts,
        timeouts: o.timeouts,
    });
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let (stop, rx) = watch::channel(false);
    let task = tokio::spawn(accept_loop(listener, shared, rx).with_subscriber(dispatch));
    Ok(RecoveryListener { addr, stop, task })
}
