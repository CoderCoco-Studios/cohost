//! The renderer relay's HTTP and WebSocket edge: the `/avatar/ws` upgrade, the task that serves one socket over the library's split
//! stream, and `GET /avatar/renderer` (DASH-AV-AVR-001 to -003, -018, -030, DSRV-WS-009, -010, -014).
use crate::listeners::LanPages;
use crate::relay::{Conn, Listener, MAX_MESSAGE_BYTES, Out, Relay, Ticket};
use crate::routes::Fail;
use crate::ws::WsListener;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Request};
use axum::http::header::{CACHE_CONTROL, CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, RETRY_AFTER};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tracing::instrument::WithSubscriber;

/// What the listener tells the relay about a request: which listener it came through and the peer's address, put in the request's
/// extensions by the listener.
#[derive(Clone)]
pub struct Peer {
    pub listener: Listener,
    pub address: Option<String>,
}

/// How long a close frame the peer does not answer is waited for: the `closeTimeout` of `ws` (DSRV-WS-014).
const CLOSE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long what a peer still sends is discarded after the 1009 close (DSRV-WS-010).
const DISCARD: Duration = Duration::from_secs(1);

/// The answer to an upgrade the relay cannot take: `503`, `retry-after: 5`, no body, the connection closed (DASH-AV-AVR-003).
fn busy() -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    let h = r.headers_mut();
    h.insert(RETRY_AFTER, HeaderValue::from_static("5"));
    h.insert(CONNECTION, HeaderValue::from_static("close"));
    h.insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    r
}

/// Accepts a `/avatar/ws` upgrade that has passed the guards and the path check: the caps are judged first and hold a place, then the
/// library validates the handshake, and a handshake it refuses is its refusal with no place taken (DSRV-WS-009).
// @spec DASH-AV-AVR-001, DASH-AV-AVR-002, DASH-AV-AVR-003, DSRV-WS-003, DSRV-WS-009, DSRV-WS-010, DSRV-LAY-004
pub async fn accept(req: Request) -> Response {
    let (mut parts, _body) = req.into_parts();
    let (Some(relay), Some(peer)) = (
        parts.extensions.get::<Relay>().cloned(),
        parts.extensions.get::<Peer>().cloned(),
    ) else {
        return crate::routes::text(StatusCode::NOT_FOUND, "not found");
    };
    let lan = parts
        .extensions
        .get::<WsListener>()
        .and_then(|l| l.lan.clone());
    let preview = crate::guards::parse_target(&parts.uri.to_string())
        .is_some_and(|t| t.param("preview") == Some("1"));
    let Ok(ticket) = relay.admit(peer.listener, preview, peer.address.as_deref()) else {
        return busy();
    };
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
        Ok(u) => u,
        Err(rejection) => return rejection.into_response(),
    };
    // A spawned task does not inherit its parent's `tracing` dispatcher.
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    upgrade
        .max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |ws| serve(ws, ticket, lan).with_subscriber(dispatch))
}

/// The close code `ws` answers a stream error with, when the library's typed error says the peer broke the protocol in a way `ws` closes
/// for: 1009 for a message or a frame over the maximum size, 1007 for a text that is not UTF-8 (DSRV-WS-010).
// @spec DSRV-WS-010, DSRV-WS-016
fn close_code(e: &axum::Error) -> Option<u16> {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = source {
        match err.downcast_ref::<tungstenite::Error>() {
            Some(tungstenite::Error::Capacity(
                tungstenite::error::CapacityError::MessageTooLong { .. },
            )) => return Some(1009),
            Some(tungstenite::Error::Utf8(_)) => return Some(1007),
            Some(_) => return None,
            None => source = err.source(),
        }
    }
    None
}

/// The writer of one socket: it takes what the core asks for, one text at a time, and reports the end of each write. A write the
/// connection does not take at the first poll is buffered until it ends, which is what the core's stuck-send rule reads (DSRV-WS-002).
pub async fn run_writer<S>(
    mut sink: S,
    mut rx: mpsc::UnboundedReceiver<Out>,
    conn: Arc<Conn>,
    close_sent: Arc<Notify>,
) where
    S: Sink<Message> + Unpin,
{
    while let Some(out) = rx.recv().await {
        match out {
            Out::Text { msg, slot } => {
                let mut write = Box::pin(sink.send(Message::Text(msg.into())));
                let ok = match futures_util::poll!(write.as_mut()) {
                    Poll::Ready(r) => r.is_ok(),
                    Poll::Pending => {
                        conn.set_buffered(true);
                        write.await.is_ok()
                    }
                };
                conn.sent(slot, ok);
                if !ok {
                    return;
                }
            }
            Out::Ping => {
                // A ping's bytes count as buffered as a text's do, so a send queued behind a ping the connection does not take is judged
                // stuck (DSRV-WS-002).
                let mut write = Box::pin(sink.send(Message::Ping(Vec::new().into())));
                let ok = match futures_util::poll!(write.as_mut()) {
                    Poll::Ready(r) => r.is_ok(),
                    Poll::Pending => {
                        conn.set_buffered(true);
                        write.await.is_ok()
                    }
                };
                if !ok {
                    return;
                }
                conn.ping_sent();
            }
            Out::Close { code, reason } => {
                let _ = sink
                    .send(Message::Close(Some(CloseFrame {
                        code,
                        reason: reason.into(),
                    })))
                    .await;
                close_sent.notify_one();
            }
        }
    }
    // The core has nothing more to send: the socket ends when its peer or the relay ends it, not here.
    std::future::pending::<()>().await;
}

/// What follows a close frame the relay asked for after the library refused a message: the frame's write is waited for and then the peer's
/// answer, at most 30 s (DSRV-WS-014), then what the peer still sends is discarded for at most 1 s, or until it closes or the stream fails
/// twice (DSRV-WS-010). The relay's terminate (`kill`) ends the wait at any point, as it ends every other wait of the socket's task
/// (DSRV-WS-015).
// @spec DSRV-WS-010, DSRV-WS-014, DSRV-WS-017
pub async fn end_refused<S>(close_sent: &Notify, kill: &Notify, incoming: &mut S)
where
    S: Stream<Item = Result<Message, axum::Error>> + Unpin,
{
    let waits = async {
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, close_sent.notified()).await;
        let _ = tokio::time::timeout(DISCARD, async {
            let mut errors = 0;
            loop {
                match incoming.next().await {
                    None | Some(Ok(Message::Close(_))) => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => {
                        errors += 1;
                        if errors >= 2 {
                            break;
                        }
                    }
                }
            }
        })
        .await;
    };
    tokio::select! {
        _ = kill.notified() => {}
        _ = waits => {}
    }
}

/// Serves one socket from the completed upgrade until its end (DSRV-WS-014): what it sends goes to the core, a message over 4096 bytes
/// is closed with 1009 and one that is not UTF-8 with 1007 (DSRV-WS-010), a close frame that goes unanswered for 30 s ends the connection, and the relay's terminate drops it
/// at once with no close frame.
// @spec DASH-AV-AVR-030, DASH-AV-AVR-033, DSRV-WS-001, DSRV-WS-010, DSRV-WS-014, DSRV-WS-016, DSRV-WS-017, DSRV-LAY-002
async fn serve(socket: WebSocket, ticket: Ticket, lan: Option<LanPages>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let Some(conn) = ticket.join(tx) else { return };
    let conn = Arc::new(conn);
    let page = lan.as_ref().map(LanPages::enter);
    let kill = conn.killed();
    let (sink, mut incoming) = socket.split();
    let close_sent = Arc::new(Notify::new());
    let mut writer = tokio::spawn(run_writer(sink, rx, conn.clone(), close_sent.clone()));
    let mut grace: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;
    let mut writer_ended = false;
    loop {
        tokio::select! {
            next = incoming.next() => match next {
                Some(Ok(Message::Text(t))) => conn.message(false, t.as_str()),
                Some(Ok(Message::Binary(_))) => conn.message(true, ""),
                Some(Ok(Message::Pong(_))) => conn.pong(),
                Some(Ok(Message::Ping(_) | Message::Close(_))) => {}
                Some(Err(e)) => {
                    if let Some(code) = close_code(&e) {
                        conn.close_with(code, "");
                        end_refused(&close_sent, &kill, &mut incoming).await;
                    }
                    break;
                }
                None => break,
            },
            _ = kill.notified() => break,
            _ = &mut writer => {
                writer_ended = true;
                break;
            }
            _ = close_sent.notified(), if grace.is_none() => {
                grace = Some(Box::pin(tokio::time::sleep(CLOSE_TIMEOUT)));
            }
            _ = async { grace.as_mut().unwrap().await }, if grace.is_some() => break,
        }
    }
    if !writer_ended {
        writer.abort();
        let _ = writer.await;
    }
    drop(incoming);
    drop(page);
    drop(conn);
}

/// `GET /avatar/renderer`: no gate, `200` with `content-type: application/json` and `cache-control: no-store`, the snapshot as
/// `JSON.stringify` writes it; any other method falls through to the 404 (DASH-AV-AVR-018, DSRV-RTE-108).
// @spec DASH-AV-AVR-018, DSRV-RTE-108
pub fn handle_renderer(parts: &Parts, path: &str) -> Option<Result<Response, Fail>> {
    if parts.method != axum::http::Method::GET || path != "/avatar/renderer" {
        return None;
    }
    let relay = parts.extensions.get::<Relay>()?;
    let mut r = Response::new(Body::from(relay.renderer()));
    let h = r.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Some(Ok(r))
}
