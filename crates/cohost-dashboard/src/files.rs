//! The UI bundle and the docs site, read from disk (DASH-SRV-HTTP-001, DASH-SRV-BUILD-001 to -005, DASH-SRV-DOCS-001 to -011).
use crate::guards::Target;
use crate::routes::Fail;
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use std::path::{Path, PathBuf};

/// The built UI: `services/dashboard/dist-ui` under the workspace root of `cwd`, or under `cwd` when there is none.
// @spec DASH-SRV-BUILD-001
pub fn locate_ui_dir(_cwd: &Path) -> PathBuf {
    todo!()
}

/// The docs directory: `docs/.vitepress/dist` under the workspace root of `cwd`, or under `cwd` when there is none.
// @spec DASH-SRV-DOCS-001
pub fn locate_docs_dir(_cwd: &Path) -> PathBuf {
    todo!()
}

/// The UI's own requests: `GET /` and `GET`/`HEAD` for `/assets/*` and `/favicon.svg`. `None` for anything else.
// @spec DASH-SRV-HTTP-001, DASH-SRV-BUILD-003, DASH-SRV-BUILD-004, DASH-SRV-BUILD-005
pub fn handle_ui(
    _dir: &Path,
    _cohost_name: &str,
    _method: &Method,
    _headers: &HeaderMap,
    _target: &Target,
) -> Option<Result<Response, Fail>> {
    todo!()
}

/// `GET`/`HEAD` for `/cohost` and `/cohost/...` from the built docs; `None` for anything else.
// @spec DASH-SRV-DOCS-001, DASH-SRV-DOCS-002, DASH-SRV-DOCS-003, DASH-SRV-DOCS-004, DASH-SRV-DOCS-005, DASH-SRV-DOCS-006, DASH-SRV-DOCS-007, DASH-SRV-DOCS-008, DASH-SRV-DOCS-009, DASH-SRV-DOCS-010, DASH-SRV-DOCS-011
pub fn handle_docs(
    _dir: &Path,
    _method: &Method,
    _headers: &HeaderMap,
    _target: &Target,
) -> Option<Result<Response, Fail>> {
    todo!()
}
