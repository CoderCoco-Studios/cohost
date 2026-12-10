//! The client of the services' own HTTP servers and the limits of what it reads (DSRV-UP-001 to DSRV-UP-010).
//!
//! One `hyper-util` legacy client over `hyper`, `http` only, with no pool: each request opens a connection of its own, so a
//! connection the service has closed is never reused (dashboard-server design, "Outgoing requests").
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::body::Incoming;
use hyper::header::{ACCEPT, CONTENT_LENGTH, HeaderMap};
use hyper::{Request, Response, Uri};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, timeout_at};
use url::Url;

/// How long each kind of upstream request may take and how much of its reply the server reads (DSRV-UP-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The one deadline of a pick-list request: connection, headers and body together (DASH-SET-OPT-003).
    pub options_deadline: Duration,
    /// The most a pick-list reply may hold (DASH-SET-OPT-004).
    pub options_max_bytes: usize,
    /// How long an audio reply may take to arrive whole (DSRV-UP-006).
    pub audio_deadline: Duration,
    /// The most an audio reply may hold (DSRV-UP-005).
    pub audio_max_bytes: usize,
    /// How many audio fetches run at the same time across both listeners; a further request waits its turn (DSRV-UP-011).
    pub audio_concurrency: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            options_deadline: Duration::from_secs(3),
            options_max_bytes: 1024 * 1024,
            audio_deadline: Duration::from_secs(30),
            audio_max_bytes: 64 * 1024 * 1024,
            audio_concurrency: 16,
        }
    }
}

/// Why an upstream request produced no reply or no whole reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// No connection, no HTTP answer, or an address the client does not request (DSRV-UP-002).
    Unreachable,
    /// The deadline passed.
    Timeout,
    /// The connection ended or failed while the body was read.
    Dropped,
    /// The body is larger than the limit.
    TooLarge,
}

/// The client of the upstream services.
#[derive(Clone)]
pub struct Upstream {
    client: Client<HttpConnector, Empty<Bytes>>,
    pub limits: Limits,
    /// One permit for each audio fetch that may run now (DSRV-UP-011); shared by every clone, so by both listeners.
    audio_slots: Arc<Semaphore>,
}

impl std::fmt::Debug for Upstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upstream")
            .field("limits", &self.limits)
            .finish()
    }
}

impl Default for Upstream {
    fn default() -> Self {
        Upstream::new(Limits::default())
    }
}

/// The address `base` followed by `path` as text, which `fetch` would parse as one URL: `None` for an address this client does not
/// request (not `http`, with a user name or a password, with no host) and for one whose scheme, host or port is not `base`'s.
fn target(base: &str, path: &str) -> Option<Uri> {
    let base_url = Url::parse(base).ok()?;
    let mut url = Url::parse(&format!("{base}{path}")).ok()?;
    url.set_fragment(None);
    let same = url.scheme() == base_url.scheme()
        && url.host_str() == base_url.host_str()
        && url.port_or_known_default() == base_url.port_or_known_default();
    let plain = url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| !h.is_empty());
    (same && plain).then(|| url.as_str().parse().ok()).flatten()
}

/// Why the client does not request `base`, or `None` when it does. The text never holds the address, which may carry a password.
pub fn unusable(base: &str) -> Option<String> {
    let Ok(url) = Url::parse(base) else {
        return Some("it is not a URL".into());
    };
    if url.scheme() != "http" {
        return Some(if url.scheme() == "https" {
            "its scheme is https, and https is not supported: the client makes plain http requests only".into()
        } else {
            format!("its scheme is {}, and only http is supported", url.scheme())
        });
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Some("it holds a user name or a password".into());
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Some("it has no host".into());
    }
    None
}

impl Upstream {
    pub fn new(limits: Limits) -> Self {
        Upstream {
            client: Client::builder(TokioExecutor::new())
                .pool_max_idle_per_host(0)
                .build_http(),
            limits,
            audio_slots: Arc::new(Semaphore::new(limits.audio_concurrency.max(1))),
        }
    }

    /// A place for one audio fetch: the permit is held until it is dropped. A request that has to wait keeps its place in the
    /// order of arrival, and one that is dropped while it waits leaves the queue holding nothing (DSRV-UP-011).
    // @spec DSRV-UP-011
    pub async fn audio_slot(&self) -> OwnedSemaphorePermit {
        self.audio_slots
            .clone()
            .acquire_owned()
            .await
            .expect("the audio semaphore is never closed")
    }

    /// `GET <base><path>` with `host` and, when given, `accept`, until `deadline`: the status line and headers, the body unread.
    // @spec DSRV-UP-001, DSRV-UP-002
    pub async fn send(
        &self,
        base: &str,
        path: &str,
        accept: Option<&str>,
        deadline: Instant,
    ) -> Result<Response<Incoming>, Fault> {
        let uri = target(base, path).ok_or(Fault::Unreachable)?;
        let mut req = Request::builder().method("GET").uri(uri);
        if let Some(a) = accept {
            req = req.header(ACCEPT, a);
        }
        let req = req
            .body(Empty::<Bytes>::new())
            .map_err(|_| Fault::Unreachable)?;
        match timeout_at(deadline, self.client.request(req)).await {
            Err(_) => Err(Fault::Timeout),
            Ok(Err(_)) => Err(Fault::Unreachable),
            Ok(Ok(r)) => Ok(r),
        }
    }
}

/// The length a reply declares, when it declares one a client would read.
pub fn declared_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The whole body of a reply, read until `deadline` and refused beyond `max` bytes. The buffer is reserved at the length the
/// reply declares, never more than `max`, and otherwise grows by doubling but never past `max`, so the memory held is the body's
/// own size and not up to half as much again.
pub async fn read_body(
    mut body: Incoming,
    deadline: Instant,
    max: usize,
    declared: Option<u64>,
) -> Result<Vec<u8>, Fault> {
    let mut out = Vec::with_capacity(declared.map_or(0, |n| n.min(max as u64) as usize));
    loop {
        match timeout_at(deadline, body.frame()).await {
            Err(_) => return Err(Fault::Timeout),
            Ok(None) => return Ok(out),
            Ok(Some(Err(_))) => return Err(Fault::Dropped),
            Ok(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    let need = out.len() + data.len();
                    if need > max {
                        return Err(Fault::TooLarge);
                    }
                    if need > out.capacity() {
                        let target = need.max(out.capacity().saturating_mul(2)).min(max);
                        out.reserve_exact(target - out.len());
                    }
                    out.extend_from_slice(data);
                }
            }
        }
    }
}
