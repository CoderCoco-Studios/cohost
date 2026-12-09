//! `PUT /secrets/:path` and `PUT /secrets` (DSRV-RTE-065 to -073). Not built yet.
use axum::response::Response;
use cohost_store::error::StoreError;
use cohost_store::store::WriteResult;

/// Replaces each submitted value in `text` with `[redacted]` (DSRV-RTE-069).
pub fn scrub(_text: &str, _values: &[String]) -> String {
    todo!("the scrub")
}

/// The answer to a write of the store that did not commit; `None` for a commit (DSRV-RTE-068).
pub fn refusal(
    _multi: bool,
    _values: &[String],
    _result: Result<WriteResult, StoreError>,
) -> Option<Response> {
    todo!("the refusal")
}
