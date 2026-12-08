//! The Host and Origin guards, written on the header's own text (DSRV-HTTP-003), and the request path (DASH-SRV-HTTP-019).
use axum::http::HeaderMap;

pub fn host_allowed(_host: Option<&str>) -> bool {
    todo!()
}

pub fn host_permitted(_host: Option<&str>, _allowed: &[String]) -> bool {
    todo!()
}

pub fn origin_allowed(_origin: &str, _host: Option<&str>) -> bool {
    todo!()
}

pub fn ws_origin_allowed(_origin: Option<&str>, _host: Option<&str>) -> bool {
    todo!()
}

pub fn lan_allows(_method: &str, _pathname: &str) -> bool {
    todo!()
}

pub fn is_state_changing(_method: &str) -> bool {
    todo!()
}

/// The request target as the routes see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: String,
    pub has_sink: bool,
}

pub fn parse_target(_target: &str) -> Option<Target> {
    todo!()
}

pub fn host_text(_headers: &HeaderMap) -> Option<String> {
    todo!()
}

pub fn origin_text(_headers: &HeaderMap) -> Option<String> {
    todo!()
}
