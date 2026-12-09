//! The avatar model routes (DSRV-RTE-088 to -095). Stubs until the code step.
use crate::guards::Target;
use crate::routes::{App, Fail};
use axum::http::request::Parts;
use axum::response::Response;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

/// A model file opened for serving: the open handle, its size and the etag its size and modification time make.
pub struct OpenModel {
    pub file: File,
    pub len: u64,
    pub etag: String,
}

/// Opens `path` as DSRV-RTE-088 says, or `None`.
pub fn open_model(_path: &Path) -> Option<OpenModel> {
    None
}

/// Whether `If-None-Match` (the values joined by `, `) matches `etag` (DSRV-RTE-090).
pub fn not_modified(_if_none_match: &str, _etag: &str) -> bool {
    false
}

/// The gate's refusal of `DELETE /avatar/models/<name>` (DSRV-RTE-091).
pub fn gate_refusal(_busy: bool) -> Response {
    Response::new(axum::body::Body::empty())
}

/// The model routes' answer, or `None` for a request they do not own.
pub async fn handle_models(
    _app: &Arc<App>,
    _parts: &Parts,
    _target: &Target,
) -> Option<Result<Response, Fail>> {
    None
}
