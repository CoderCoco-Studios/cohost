//! The `/ws` socket: the upgrade the feed accepts and the task that serves one socket. The guards and the path check have run in the
//! listener by the time a request gets here (DSRV-WS-003), so what the WebSocket library refuses in a handshake is refused after them.
use crate::feed::{Feed, Frame, Outbox, Socket, run_writer};
use crate::listeners::LanPages;
use axum::extract::FromRequestParts;
use axum::extract::Request;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use tracing::instrument::WithSubscriber;

/// What a listener tells the socket about itself: whether its tool events are redacted (DASH-SET-FEED-011) and, for the LAN
/// listener, the count its sockets join (DSRV-LAY-002). Put in the request's extensions by the listener.
#[derive(Clone)]
pub struct WsListener {
    pub redact: bool,
    pub lan: Option<LanPages>,
}

/// The feed a router serves `/ws` from, and the cap of one socket's queue; put in the request's extensions by the router.
#[derive(Clone)]
pub struct FeedState {
    pub feed: Feed,
    pub queue_cap: usize,
}

/// Accepts the upgrade of `/ws`. A handshake that the library refuses is its refusal; anything else switches protocols and serves the
/// socket until it ends.
// @spec DSRV-WS-003, DSRV-HTTP-006, DASH-HOST-001
pub async fn accept(req: Request) -> Response {
    let (mut parts, _body) = req.into_parts();
    let (Some(state), Some(listener)) = (
        parts.extensions.get::<FeedState>().cloned(),
        parts.extensions.get::<WsListener>().cloned(),
    ) else {
        return crate::routes::text(axum::http::StatusCode::NOT_FOUND, "not found");
    };
    // Counted from before the handshake is judged until the socket is gone, so a stop waits for a socket that is being upgraded.
    let socket = state.feed.socket();
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
        Ok(u) => u,
        Err(rejection) => return rejection.into_response(),
    };
    // A spawned task does not inherit its parent's `tracing` dispatcher.
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    upgrade.on_upgrade(move |ws| serve(ws, state, listener, socket).with_subscriber(dispatch))
}

fn message(frame: Frame) -> Message {
    match frame {
        Frame::Text(t) => Message::Text(t.into()),
        Frame::Close { code, reason } => Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })),
    }
}

/// Serves one socket from the completed upgrade until its end: the snapshots and the replay go out through its queue, and the socket
/// is read so that a peer's close or a dead connection ends the task. What the client sends is ignored, as long as it is a message
/// the WebSocket library accepts (DSRV-HTTP-006), and the server pings nothing and closes no idle socket (DSRV-WS-006,
/// DSRV-WS-007). The task ends too when the feed stops or has stopped, and the connection is dropped without a close frame
/// (DSRV-WS-008).
// @spec DSRV-LAY-002, DSRV-WS-002, DSRV-WS-004, DSRV-WS-006, DSRV-WS-007, DSRV-WS-008, DASH-SRV-HTTP-012
async fn serve(socket: WebSocket, state: FeedState, listener: WsListener, _counted: Socket) {
    let _page = listener.lan.as_ref().map(LanPages::enter);
    let feed = state.feed;
    let out = Outbox::new(state.queue_cap);
    let Some(id) = feed.connect(listener.redact, out.clone()) else {
        return;
    };
    let (sink, mut incoming) = socket.split();
    let sink = Box::pin(sink.with(|f: Frame| std::future::ready(Ok::<_, axum::Error>(message(f)))));
    let mut writer = tokio::spawn(run_writer(sink, out.clone()));
    let replay = {
        let feed = feed.clone();
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        tokio::spawn(
            async move {
                if let Err(err) = feed.replay(id).await {
                    tracing::error!(err = %err, "connect replay failed");
                }
            }
            .with_subscriber(dispatch),
        )
    };
    let mut stopped = feed.stopped();
    loop {
        tokio::select! {
            next = incoming.next() => match next {
                Some(Ok(_)) => {}
                _ => break,
            },
            _ = &mut writer => break,
            _ = stopped.wait_for(|s| *s) => break,
        }
    }
    writer.abort();
    replay.abort();
    feed.disconnect(id);
    // An aborted task is dropped (and, with it, its half of the socket) only once it has been polled again: wait for that, so the
    // connection is gone when this task ends.
    let _ = writer.await;
    let _ = replay.await;
}
