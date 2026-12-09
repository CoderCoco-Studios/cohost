//! `GET` and `PUT /avatar/expressions` and `PUT /personality` (DSRV-RTE-031 to -038).
use crate::guards::Target;
use crate::routes::{App, Fail};
use axum::body::Body;
use axum::http::request::Parts;
use axum::response::Response;
use cohost_store::store::WriteResult;

/// Whether a request is one of the three routes'.
pub fn is_settings_route(_parts: &Parts, _target: &Target) -> bool {
    false
}

/// The answer to a request `is_settings_route` accepted.
pub async fn handle_settings(
    _app: &App,
    _parts: &Parts,
    _body: Body,
    _target: &Target,
) -> Result<Response, Fail> {
    unimplemented!()
}

/// The answer to a write the store did not commit, or `None` for one it did.
pub fn refused_write(_result: &WriteResult) -> Option<Response> {
    unimplemented!()
}

/// The value of `x-cohost-warning` for a warning text (DSRV-RTE-036).
pub fn warning_header(_text: &str) -> String {
    unimplemented!()
}

/// `/^\d+$/.test(etag) ? Number(etag) : -1` (DSRV-RTE-033).
pub fn expected_revision(_etag: &str) -> f64 {
    unimplemented!()
}
