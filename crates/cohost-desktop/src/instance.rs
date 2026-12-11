//! One instance (DESK-PROC-003, -006, -009, -017, -019): where a second launch looks for the running app, how it asks it, and what it
//! reports. The deciding is `lifecycle::classify_probe` and `lifecycle::plan_start`; this module is the I/O under them, in thin functions
//! that take their dependencies (address, port, limit, nonce directory, standard error) as arguments.

use crate::lifecycle::{Probe, RAISE_STATUS, classify_probe};
use crate::nonce::nonce_path;
use crate::routes::RAISE_HEADER;
use cohost_dashboard::embed::{LocationRefused, StoredPortError, stored_port};
use cohost_dashboard::locations::Given;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Bytes;
use hyper::http::{HeaderValue, Method, Request, header};
use hyper_util::rt::TokioIo;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

/// The most of an answer the app reads: the identity body is 24 bytes.
const ANSWER_CAP: usize = 4096;

/// The `dashboard.port` of the settings schema's defaults, which is the port the server's config recovery mode binds when the stored
/// `dashboard` section cannot be used: the library's own rule (`recovery_address`), so the app and the server cannot differ. It has no
/// failure path.
pub fn schema_default_port() -> u16 {
    cohost_dashboard::recovery::recovery_address(None).port
}

/// The port to probe: the stored one, the schema default when the store cannot be read (DESK-PROC-009).
pub fn port_or_default(stored: Result<u16, StoredPortError>) -> u16 {
    stored.unwrap_or_else(|_| schema_default_port())
}

/// The port to probe, read through the library's read-only open at the locations it resolves from `given` (DESK-PROC-009, DESK-PROC-019).
/// Blocking: a caller on an async task runs it on the blocking pool.
// @spec DESK-PROC-009, DESK-PROC-019
pub fn probe_port(given: &Given) -> u16 {
    port_or_default(stored_port(given))
}

/// A header-less exchange that failed.
enum Failure {
    /// The whole exchange did not finish within the limit.
    Late,
    /// The connection or the exchange failed.
    Failed(String),
}

struct Answer {
    status: u16,
    body: Vec<u8>,
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// One HTTP/1.1 request to `host:port` (an address as `window::shown_address` gives it), bound as a whole, connect to last byte read, by
/// `limit`. A redirect is an answer like any other: it is never followed.
async fn exchange(
    host: &str,
    port: u16,
    method: Method,
    path: &str,
    extra: Option<HeaderValue>,
    limit: Duration,
) -> Result<Answer, Failure> {
    let failed = |e: &dyn std::fmt::Display| Failure::Failed(e.to_string());
    let run = async {
        let stream = TcpStream::connect(format!("{host}:{port}"))
            .await
            .map_err(|e| failed(&e))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| failed(&e))?;
        let _driver = AbortOnDrop(tokio::spawn(async move {
            let _ = connection.await;
        }));
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("{host}:{port}"))
            .header(header::CONNECTION, "close");
        if let Some(v) = extra {
            builder = builder.header(RAISE_HEADER, v);
        }
        let request = builder
            .body(Empty::<Bytes>::new())
            .map_err(|e| failed(&e))?;
        let response = sender.send_request(request).await.map_err(|e| failed(&e))?;
        let status = response.status().as_u16();
        let body = Limited::new(response.into_body(), ANSWER_CAP)
            .collect()
            .await
            .map_err(|e| failed(&e))?
            .to_bytes()
            .to_vec();
        Ok(Answer { status, body })
    };
    tokio::time::timeout(limit, run)
        .await
        .unwrap_or(Err(Failure::Late))
}

/// An address that answered the probe as a running instance of the app. Only `probe` makes one, so `ask_to_raise` cannot be called for an
/// address the probe did not classify as the app.
#[derive(Debug, Clone)]
pub struct FoundApp {
    host: String,
    port: u16,
}

impl FoundApp {
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

/// What the probe found: its classification, and the instance when it is the app.
#[derive(Debug, Clone)]
pub struct Probed {
    probe: Probe,
    app: Option<FoundApp>,
}

impl Probed {
    /// The classification `lifecycle::plan_start` takes.
    pub fn classification(&self) -> Probe {
        self.probe
    }

    /// The running instance, when the port answered as the app.
    pub fn into_app(self) -> Option<FoundApp> {
        self.app
    }
}

/// Asks `GET /app/identity` at `host:port` and classifies the answer: the app only for status 200 with its fixed body within `limit`
/// (2 seconds in the app, `lifecycle::PROBE_TIMEOUT_MS`). A refused connection, a late or unreadable answer and a redirect are not the app.
// @spec DESK-PROC-006, DESK-PROC-003, DESK-PROC-009
pub async fn probe(host: &str, port: u16, limit: Duration) -> Probed {
    let started = Instant::now();
    let answer = exchange(host, port, Method::GET, "/app/identity", None, limit).await;
    let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let probe = match answer {
        Ok(a) => classify_probe(Some(a.status), &String::from_utf8_lossy(&a.body), elapsed),
        Err(_) => classify_probe(None, "", elapsed),
    };
    let app = (probe == Probe::App).then(|| FoundApp {
        host: host.to_string(),
        port,
    });
    Probed { probe, app }
}

/// Why a second launch could not raise the running app's window. No variant holds the nonce.
#[derive(Debug)]
enum RaiseError {
    NoDataDirectory(String),
    FileUnreadable { path: PathBuf, cause: String },
    FileEmpty(PathBuf),
    FileUnusable(PathBuf),
    NotAnswered(Duration),
    Failed(String),
    Answered(u16),
}

impl std::fmt::Display for RaiseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RaiseError::NoDataDirectory(c) => write!(f, "no raise nonce file can be read: {c}"),
            RaiseError::FileUnreadable { path, cause } => {
                write!(
                    f,
                    "the raise nonce file {} cannot be read: {cause}",
                    path.display()
                )
            }
            RaiseError::FileEmpty(p) => write!(f, "the raise nonce file {} is empty", p.display()),
            RaiseError::FileUnusable(p) => write!(
                f,
                "the raise nonce file {} does not hold a value that can be sent as a header",
                p.display()
            ),
            RaiseError::NotAnswered(limit) => write!(
                f,
                "the running app did not answer within {} seconds",
                limit.as_secs_f64()
            ),
            RaiseError::Failed(c) => write!(f, "the request to the running app failed: {c}"),
            RaiseError::Answered(s) => write!(f, "the running app answered {s}, not 204"),
        }
    }
}

/// The most the nonce file may hold: the nonce is 43 characters, so a longer file is not one this app wrote.
const NONCE_FILE_CAP: u64 = 64;

/// Reads the nonce file at `data_dir` as the header value to send. Blocking: a caller on an async task runs it on the blocking pool.
fn nonce_header(data_dir: Result<PathBuf, LocationRefused>) -> Result<HeaderValue, RaiseError> {
    use std::io::Read;
    let dir = data_dir.map_err(|c| RaiseError::NoDataDirectory(c.to_string()))?;
    let path = nonce_path(&dir);
    let unreadable = |cause: String| RaiseError::FileUnreadable {
        path: path.clone(),
        cause,
    };
    let mut content = Vec::new();
    std::fs::File::open(&path)
        .and_then(|f| f.take(NONCE_FILE_CAP + 1).read_to_end(&mut content))
        .map_err(|e| unreadable(e.to_string()))?;
    if content.len() as u64 > NONCE_FILE_CAP {
        return Err(unreadable(format!(
            "it is longer than {NONCE_FILE_CAP} bytes"
        )));
    }
    if content.is_empty() {
        return Err(RaiseError::FileEmpty(path));
    }
    let mut value =
        HeaderValue::from_bytes(&content).map_err(|_| RaiseError::FileUnusable(path))?;
    value.set_sensitive(true);
    Ok(value)
}

/// Asks the running app that the probe found to raise its window: reads the nonce file under `data_dir` (the directory the library resolved),
/// sends `POST /app/raise` with its content as `X-Cohost-Raise` and with no `Origin`, and answers the exit status of the second launch:
/// `RAISE_STATUS` (0) on 204, else 1 after writing one error line to `stderr` that names the cause and not the nonce.
// @spec DESK-PROC-017, DESK-PROC-003, DESK-PROC-019
pub async fn ask_to_raise(
    found: &FoundApp,
    data_dir: Result<PathBuf, LocationRefused>,
    limit: Duration,
    stderr: &mut (dyn Write + Send),
) -> i32 {
    let outcome = async {
        let nonce = nonce_header(data_dir)?;
        match exchange(
            &found.host,
            found.port,
            Method::POST,
            "/app/raise",
            Some(nonce),
            limit,
        )
        .await
        {
            Ok(a) if a.status == 204 => Ok(()),
            Ok(a) => Err(RaiseError::Answered(a.status)),
            Err(Failure::Late) => Err(RaiseError::NotAnswered(limit)),
            Err(Failure::Failed(c)) => Err(RaiseError::Failed(c)),
        }
    }
    .await;
    match outcome {
        Ok(()) => RAISE_STATUS,
        Err(e) => {
            let _ = writeln!(
                stderr,
                "cohost: cannot ask the running app to raise its window: {e}"
            );
            1
        }
    }
}
