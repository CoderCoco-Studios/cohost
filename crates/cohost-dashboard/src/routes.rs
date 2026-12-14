//! The routes: one request handler both listeners serve (DSRV-LAY-004), the gate and unlock routes, `GET /health`, the UI bundle, the
//! docs site, the 404 and the one error rule of DASH-SRV-HTTP-004.
use crate::access::{Asked, Gate, UnlockLinks, handle_unlock};
use crate::body::not_utf8;
use crate::feed::Feed;
use crate::files::{handle_docs, handle_ui};
use crate::guards::{Target, parse_target};
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use cohost_config::egress::ServiceUrls;
use cohost_store::store::Store;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What the routes run over.
pub struct App {
    /// The one gate (DASH-SRV-CTRL-011) over the settings store.
    pub gate: Gate,
    /// The unlock link's nonces (DASH-SHELL-UNL-002).
    pub links: UnlockLinks,
    /// The built UI (`services/dashboard/dist-ui`); its files are read per request (DASH-SRV-BUILD-005).
    pub ui_dir: PathBuf,
    /// Whether the app runs in the installed layout, which decides what the page says while the UI is not built (DASH-SRV-BUILD-005).
    pub installed: bool,
    /// The built docs site (`docs/.vitepress/dist`); its files are read per request (DASH-SRV-DOCS-001).
    pub docs_dir: PathBuf,
    /// `cohost.name`, which fills `__COHOST_NAME__` in the page (DASH-SRV-HTTP-001).
    pub cohost_name: String,
    /// The settings store the read routes answer from (`personality`, the assembled configuration); the one the gate holds.
    pub store: Arc<Mutex<Store>>,
    /// Whether the dashboard was started with `--advanced` (DASH-SRV-CTRL-012), which `GET /services/control` reports.
    pub advanced: bool,
    /// The default addresses of the services, from the environment (DSRV-RTE-003).
    pub urls: ServiceUrls,
    /// The live feed, whose `services` snapshot `GET /services` answers.
    pub feed: Feed,
    /// The voice service's address, from the environment (DSRV-RTE-006).
    pub voice_url: String,
    /// The client of the services' own servers, with its limits (DSRV-UP-001).
    pub upstream: crate::upstream::Upstream,
    /// The client of the `/viewers` routes, which waits for memory's replies (DSRV-RTE-007).
    pub viewers: Arc<crate::viewers::Viewers>,
    /// The caps and the expiry of an injected upload, from the settings at start (DSRV-RTE-025).
    pub uploads: crate::uploads::Uploads,
    /// The data directory the projections are written under, `<data>/projections/<unit>/settings.json` (DSRV-RTE-029). Required, with
    /// no default: a state built without naming one would write the projections a developer's running containers mount.
    pub data_dir: PathBuf,
    /// The server's one bus port, which the routes that publish append to (DSRV-RTE-004).
    pub bus: Arc<dyn crate::bus::BusPort>,
    /// What the config routes take from the avatar and stack slices (DSRV-RTE-054).
    pub host: Arc<dyn crate::config::ConfigHost>,
    /// The seam the secret routes' tests use to hold or fail a request at a chosen step (DSRV-RTE-066, DSRV-RTE-069); the default does
    /// nothing.
    pub secret_hooks: Arc<dyn crate::secrets::SecretHooks>,
    /// The model store and the applied view the model routes answer from (DSRV-RTE-095); the one the host holds.
    pub models: Arc<crate::avatar::AvatarModels>,
    /// The stack service the action routes run over (DSRV-STK-001); none when the server was given no stack, and then they answer 503
    /// (DSRV-STK-014).
    pub stack: Option<Arc<crate::stack::StackService>>,
    /// The host helpers the helper routes run over (DSRV-HLP-001); a server given none reports the helper `unavailable`.
    pub helpers: Arc<crate::helpers::Helpers>,
    /// How a save waits out a busy settings store between two attempts (DSRV-RTE-026): the runtime's timer in the server, a recorder in a
    /// test.
    pub busy_wait: crate::storewrite::BusyWait,
    /// Asks the start to stop normal operation and run again (DSRV-START-024): a restore or an import that left a store normal mode
    /// would not have started on asks through it once its answer is sent. Nothing waits for it in a server no start runs.
    pub again: RunAgain,
}

/// The request for the start to run again (DSRV-START-024): asked once by a store route, waited for by `start::Running`.
#[derive(Clone, Default)]
pub struct RunAgain(Arc<(std::sync::atomic::AtomicBool, tokio::sync::Notify)>);

impl RunAgain {
    pub fn new() -> RunAgain {
        RunAgain::default()
    }

    /// Asks for the start to run again; asking twice is asking once.
    pub fn ask(&self) {
        self.0.0.store(true, std::sync::atomic::Ordering::SeqCst);
        self.0.1.notify_waiters();
    }

    /// Whether it was asked for.
    pub fn asked(&self) -> bool {
        self.0.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Returns once it was asked for, at once when it already was.
    pub async fn wait(&self) {
        loop {
            let n = self.0.1.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.asked() {
                return;
            }
            n.await;
        }
    }
}

/// Why a handler did not produce its answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Fail {
    /// The body was over the route's cap: 413 (DASH-SRV-HTTP-011).
    TooLarge,
    /// The body was not valid UTF-8: 400 (DASH-SRV-HTTP-018).
    NotUtf8,
    /// Any other failure: logged as `request failed` and answered 500 with its text (DASH-SRV-HTTP-004).
    Error(String),
}

impl Fail {
    /// A failed `fs` call as Node's `String(err)` prints it: `Error: <CODE>: <description>, <syscall> '<path>'`. A read of a
    /// directory is `EISDIR`, which Node reports from the `read` call and without a path. An errno without an entry below keeps the
    /// operating system's own text.
    pub fn io(e: &std::io::Error, syscall: &str, path: &std::path::Path) -> Self {
        let Some((code, what)) = e.raw_os_error().and_then(errno_text) else {
            return Fail::Error(e.to_string());
        };
        if code == "EISDIR" && syscall == "open" {
            return Fail::Error(format!("Error: {code}: {what}, read"));
        }
        Fail::Error(format!(
            "Error: {code}: {what}, {syscall} '{}'",
            path.display()
        ))
    }
}

/// An errno's name and libuv's description of it, as Node's errors carry them.
// @spec DSRV-RTE-105
pub(crate) fn errno_text(n: i32) -> Option<(&'static str, &'static str)> {
    Some(match n {
        libc::EPERM => ("EPERM", "operation not permitted"),
        libc::ENOENT => ("ENOENT", "no such file or directory"),
        libc::EIO => ("EIO", "i/o error"),
        libc::ENXIO => ("ENXIO", "no such device or address"),
        libc::ENOMEM => ("ENOMEM", "not enough memory"),
        libc::EACCES => ("EACCES", "permission denied"),
        libc::EBUSY => ("EBUSY", "resource busy or locked"),
        libc::EEXIST => ("EEXIST", "file already exists"),
        libc::ENOTDIR => ("ENOTDIR", "not a directory"),
        libc::EISDIR => ("EISDIR", "illegal operation on a directory"),
        libc::EINVAL => ("EINVAL", "invalid argument"),
        libc::ENFILE => ("ENFILE", "file table overflow"),
        libc::EMFILE => ("EMFILE", "too many open files"),
        libc::ENOSPC => ("ENOSPC", "no space left on device"),
        libc::EROFS => ("EROFS", "read-only file system"),
        libc::ENAMETOOLONG => ("ENAMETOOLONG", "name too long"),
        libc::ELOOP => ("ELOOP", "too many symbolic links encountered"),
        libc::ETXTBSY => ("ETXTBSY", "text file is busy"),
        libc::EFBIG => ("EFBIG", "file too large"),
        libc::EMLINK => ("EMLINK", "too many links"),
        libc::ENOTEMPTY => ("ENOTEMPTY", "directory not empty"),
        libc::EXDEV => ("EXDEV", "cross-device link not permitted"),
        _ => return None,
    })
}

/// A response with a text body and no `content-type`, as the Node server's `res.writeHead(status); res.end(text)` writes it.
pub fn text(status: StatusCode, body: &'static str) -> Response {
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    r
}

/// The error text of the 500 answer when a request target does not parse (DASH-SRV-HTTP-004, DASH-SRV-HTTP-020).
pub const INVALID_URL: &str = "TypeError: Invalid URL";

/// The one error rule (DASH-SRV-HTTP-004, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018): a handler's answer, or the answer to its failure.
/// `path` is the request's path alone, never its query string, which can hold a nonce (DASH-SHELL-UNL-002).
// @spec DASH-SRV-HTTP-004, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018
pub fn finish(path: &str, result: Result<Response, Fail>) -> Response {
    match result {
        Ok(r) => r,
        Err(Fail::TooLarge) => crate::body::too_large(),
        Err(Fail::NotUtf8) => not_utf8(),
        Err(Fail::Error(err)) => {
            tracing::error!(err = %err, path = %path, "request failed");
            let mut r = Response::new(Body::from(err));
            *r.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            r
        }
    }
}

/// Runs a blocking file read off the async threads; a read that panics is a failed request.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Fail::Error(e.to_string()))
}

/// Runs the work that follows a request's body to its end on its own task: hyper drops the handler's future when the client closes the
/// connection, and the Node server's handler runs on, so a save that began is finished (its projections written, its event published)
/// whether or not anyone is left to read the answer (DSRV-RTE-042).
// @spec DSRV-RTE-042
pub(crate) async fn to_the_end<T: Send + 'static>(
    work: impl std::future::Future<Output = Result<T, Fail>> + Send + 'static,
) -> Result<T, Fail> {
    // The task logs to the subscriber the request's own does, as a spawned task does not inherit a scoped one.
    tokio::spawn(tracing::instrument::WithSubscriber::with_current_subscriber(work))
        .await
        .unwrap_or_else(|e| {
            // A panic is the error Node's handler would have thrown: `String(err)`, `Error: <message>`.
            Err(Fail::Error(match e.try_into_panic() {
                Ok(p) => format!("Error: {}", crate::stack::panic_message(p.as_ref())),
                Err(e) => e.to_string(),
            }))
        })
}

/// The routes in the order the Node server tries them: the UI, the avatar page, the renderer's status, the docs, the unlock routes, `/health`, and the 404 for the rest.
// @spec DASH-SRV-HTTP-001, DASH-SRV-HTTP-002, DASH-SRV-HTTP-003, DASH-SHELL-UNL-003, DASH-SRV-DOCS-001, DASH-SRV-DOCS-011, DSRV-RTE-001
async fn route(
    app: &Arc<App>,
    parts: &axum::http::request::Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    let (method, headers) = (&parts.method, &parts.headers);
    // No other route names a path of these three, so trying them first is not observable; their answer is the Node server's, whose handler
    // runs on when the client has gone, and a route that awaits another route's check first could be dropped before it began (DSRV-RTE-114).
    if crate::recovery_routes::is_recovery_route(parts, target) {
        return crate::recovery_routes::handle_recovery(app.clone(), parts, target).await;
    }
    // Setup is not active in normal mode, and its writes are the owner's alone in every mode (DASH-HOST-SETUP-003, DASH-HOST-SETUP-004).
    if crate::setup::is_setup_route(parts, target) {
        return crate::setup::handle_outside_setup(&app.gate, parts).await;
    }
    if crate::store_routes::is_store_route(parts, target) {
        return crate::store_routes::handle_store(app, parts, body, target).await;
    }
    let ui = {
        let (dir, installed, name, m, h, t) = (
            app.ui_dir.clone(),
            app.installed,
            app.cohost_name.clone(),
            method.clone(),
            headers.clone(),
            target.clone(),
        );
        blocking(move || handle_ui(&dir, installed, &name, &m, &h, &t)).await?
    };
    if let Some(r) = ui {
        return r;
    }
    let avatar = {
        let (dir, m, t) = (app.ui_dir.clone(), method.clone(), target.clone());
        blocking(move || crate::files::handle_avatar_page(&dir, &m, &t)).await?
    };
    if let Some(r) = avatar {
        return r;
    }
    if let Some(r) = crate::relay_ws::handle_renderer(parts, &target.path) {
        return r;
    }
    let docs = {
        let (dir, m, h, t) = (
            app.docs_dir.clone(),
            method.clone(),
            headers.clone(),
            target.clone(),
        );
        blocking(move || handle_docs(&dir, &m, &h, &t)).await?
    };
    if let Some(r) = docs {
        return r;
    }
    if let Some(r) = handle_unlock(&app.gate, &app.links, &Asked::of(parts), target).await {
        return r;
    }
    if let Some(r) = crate::reads::handle_reads(app, parts, target).await {
        return r;
    }
    if let Some(r) = crate::proxy::handle_proxies(app, parts, &target.path).await {
        return r;
    }
    if crate::writes::is_write_route(parts, target) {
        return crate::writes::handle_writes(app, parts, body, target).await;
    }
    if crate::inject::is_inject_route(parts, target) {
        return crate::inject::handle_inject(app, parts, body, target).await;
    }
    if crate::settings::is_settings_route(parts, target) {
        return crate::settings::handle_settings(app, parts, body, target).await;
    }
    if crate::secrets::is_secrets_route(parts, target) {
        return crate::secrets::handle_secrets(app, parts, body, target).await;
    }
    if crate::config::is_config_route(parts, target) {
        return crate::config::handle_config(app, parts, body, target).await;
    }
    if crate::model_routes::is_upload(parts, target) {
        return crate::model_routes::upload(app, parts, body, target).await;
    }
    if crate::stack_routes::is_stack_route(parts, target) {
        return crate::stack_routes::handle_stack(app, parts, body, target).await;
    }
    if crate::helpers::is_helpers_route(parts, target) {
        return crate::helpers::handle_helpers(app, parts, target).await;
    }
    if let Some(r) = crate::viewers::handle_viewers(app, parts, body, target).await {
        return r;
    }
    if let Some(r) = crate::model_routes::handle_models(app, parts, target).await {
        return r;
    }
    if target.path == "/health" {
        return Ok(text(StatusCode::OK, "ok"));
    }
    Ok(text(StatusCode::NOT_FOUND, "not found"))
}

// @spec DASH-SRV-HTTP-003, DASH-SRV-HTTP-004, DASH-SRV-HTTP-020
async fn dispatch(State(app): State<Arc<App>>, req: Request) -> Response {
    let Some(target) = parse_target(&req.uri().to_string()) else {
        // The path only: a query string can hold a nonce (DASH-SHELL-UNL-002).
        tracing::error!(err = INVALID_URL, path = "(unparsable)", "request failed");
        return text(StatusCode::INTERNAL_SERVER_ERROR, INVALID_URL);
    };
    if target.path == "/ws"
        && crate::listeners::is_upgrade(req.headers())
        && req.extensions().get::<crate::ws::FeedState>().is_some()
    {
        return crate::ws::accept(req).await;
    }
    if target.path == "/avatar/ws"
        && crate::listeners::is_upgrade(req.headers())
        && req.extensions().get::<crate::relay::Relay>().is_some()
    {
        return crate::relay_ws::accept(req).await;
    }
    let (parts, body) = req.into_parts();
    let result = route(&app, &parts, body, &target).await;
    finish(&target.path, result)
}

/// The routes of the full surface; the LAN listener serves a restricted view of them.
pub fn router(app: Arc<App>) -> Router {
    Router::new().fallback(dispatch).with_state(app)
}
