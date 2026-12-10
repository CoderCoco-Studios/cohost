//! A stand-in upstream server on an ephemeral port for the tests of the pick lists and the audio route: it records every request it
//! gets (the request line and the headers) and lets the test write whatever bytes it likes on the connection, then closes it.
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// One request the upstream received.
#[derive(Debug, Clone)]
pub struct Hit {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
}

impl Hit {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn names(&self) -> Vec<String> {
        self.headers.iter().map(|(k, _)| k.to_lowercase()).collect()
    }
}

pub type Handler =
    Arc<dyn Fn(Hit, TcpStream) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

pub struct Fake {
    pub url: String,
    pub hits: Arc<Mutex<Vec<Hit>>>,
}

impl Fake {
    pub fn targets(&self) -> Vec<String> {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .map(|h| format!("{} {}", h.method, h.target))
            .collect()
    }

    pub fn count(&self) -> usize {
        self.hits.lock().unwrap().len()
    }

    pub fn last(&self) -> Hit {
        self.hits
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("a request")
    }
}

/// Starts an upstream whose answer to each request is what `handler` writes.
pub async fn fake(handler: Handler) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hits: Arc<Mutex<Vec<Hit>>> = Arc::default();
    let seen = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let (handler, seen) = (handler.clone(), seen.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match s.read(&mut byte).await {
                        Ok(1) => head.push(byte[0]),
                        _ => return,
                    }
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let mut lines = text.lines();
                let mut first = lines.next().unwrap_or("").split(' ');
                let (method, target) = (
                    first.next().unwrap_or("").to_string(),
                    first.next().unwrap_or("").to_string(),
                );
                let headers = lines
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                    .collect();
                let hit = Hit {
                    method,
                    target,
                    headers,
                };
                seen.lock().unwrap().push(hit.clone());
                handler(hit, s).await;
            });
        }
    });
    Fake { url, hits }
}

/// A handler that writes `bytes` and closes.
pub fn answer(bytes: Vec<u8>) -> Handler {
    Arc::new(move |_, mut s| {
        let bytes = bytes.clone();
        Box::pin(async move {
            let _ = s.write_all(&bytes).await;
            let _ = s.shutdown().await;
        })
    })
}

/// A whole response: the status line, `extra` header lines, a `content-length` of the body and `connection: close`.
pub fn response(status: u16, extra: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status} X\r\n").into_bytes();
    for (k, v) in extra {
        out.extend(format!("{k}: {v}\r\n").bytes());
    }
    out.extend(
        format!(
            "content-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )
        .bytes(),
    );
    out.extend_from_slice(body);
    out
}

/// A JSON answer with status `status`.
pub fn json_answer(status: u16, body: &str) -> Handler {
    answer(response(
        status,
        &[("content-type", "application/json")],
        body.as_bytes(),
    ))
}

/// A handler that reads the request and never answers.
pub fn silent() -> Handler {
    Arc::new(|_, s| {
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            drop(s);
        })
    })
}

/// A handler that writes the head of a 200 answer that declares `declared` bytes (`None`: no length, the body ends with the
/// connection), then `chunk` repeated `times` times, then `end` (when `hang` is false the connection closes after).
pub fn streamed(head_extra: &'static str, chunk: Vec<u8>, times: usize, hang: bool) -> Handler {
    Arc::new(move |_, mut s| {
        let chunk = chunk.clone();
        Box::pin(async move {
            let _ = s
                .write_all(
                    format!("HTTP/1.1 200 OK\r\n{head_extra}connection: close\r\n\r\n").as_bytes(),
                )
                .await;
            for _ in 0..times {
                if s.write_all(&chunk).await.is_err() {
                    return;
                }
            }
            if hang {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            }
            let _ = s.shutdown().await;
        })
    })
}
