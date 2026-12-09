//! The renderer relay's HTTP and WebSocket edge (STUB: behavior lands after its tests).
use crate::relay::{Listener, Relay};
use crate::routes::Fail;
use axum::extract::Request;
use axum::http::request::Parts;
use axum::response::Response;

/// What the listener tells the relay about a request: which listener it came through and the peer's address, put in the request's
/// extensions by the listener.
#[derive(Clone)]
pub struct Peer {
    pub listener: Listener,
    pub address: Option<String>,
}

/// Accepts a `/avatar/ws` upgrade that has passed the guards.
pub async fn accept(_req: Request) -> Response {
    todo!()
}

/// `GET /avatar/renderer` (DASH-AV-AVR-018).
pub fn handle_renderer(_parts: &Parts, _path: &str) -> Option<Result<Response, Fail>> {
    let _: Option<&Relay> = None;
    todo!()
}
