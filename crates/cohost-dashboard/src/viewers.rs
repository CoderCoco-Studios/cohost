//! The `/viewers` routes (dashboard viewers leaf, DASH-VIEWERS-001 to -009, -018, -019, -024) and the client that waits for memory's
//! reply (DSRV-RTE-007 to -011).
use crate::bus::BusPort;
use crate::events::{Event, Json};
use crate::feed::Hook;
use crate::routes::{Fail, App};
use crate::guards::Target;
use axum::body::Body;
use axum::http::request::Parts;
use axum::response::Response;
use std::sync::Arc;
use std::time::Duration;

/// How long a `/viewers` route waits for memory's `memory.viewers.reply`.
pub const REPLY_TIMEOUT: Duration = Duration::from_millis(3000);

/// A `memory.viewers.reply`.
pub struct Reply {
    pub ok: bool,
    pub data: Option<Json>,
}

/// The gate's refusal.
pub fn refusal(_busy: bool) -> Response {
    Response::new(Body::empty())
}

/// Publishes `memory.viewers.request`s and matches memory's replies.
pub struct Viewers {
    _bus: Arc<dyn BusPort>,
}

impl Viewers {
    pub fn new(bus: Arc<dyn BusPort>, _timeout: Duration) -> Arc<Viewers> {
        Arc::new(Viewers { _bus: bus })
    }

    pub fn on_reply(&self, _ev: &Event) {}

    pub fn hook(self: &Arc<Self>) -> Hook<Event> {
        Arc::new(|_| {})
    }

    pub fn pending(&self) -> usize {
        0
    }

    pub async fn request(&self, _op: Json) -> Result<Option<Reply>, Fail> {
        Ok(None)
    }
}

/// The answer to a `/viewers` request, or `None` for a request none of the routes names.
pub async fn handle_viewers(
    _app: &App,
    _parts: &Parts,
    _body: Body,
    _target: &Target,
) -> Option<Result<Response, Fail>> {
    None
}
