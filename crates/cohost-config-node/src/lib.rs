//! The napi wrapper of `cohost-config`: it converts between napi values and the functions of the pure crate and holds no logic
//! of its own (CORE-LAY-003). A failure is thrown as an error whose message is the JSON of `CoreError::to_json` (CORE-BND-002).

use cohost_config::error::CoreError;
use napi::{Error, Result, Status};
use napi_derive::napi;
use std::path::{Path, PathBuf};

fn fail(err: CoreError) -> Error {
    Error::new(Status::GenericFailure, err.to_json())
}

fn text(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

/// The crate's version, which the facade compares with the one it was built against (CORE-BND-007).
#[napi]
pub fn version() -> String {
    cohost_config::VERSION.to_string()
}

/// The nearest directory at or above `start` (default: the working directory) holding `pnpm-workspace.yaml`.
#[napi]
pub fn find_workspace_root(start: Option<String>) -> Option<String> {
    let start = start.map_or_else(
        || std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        PathBuf::from,
    );
    cohost_config::paths::find_workspace_root(&start).map(text)
}

#[napi]
pub fn config_dir() -> String {
    text(cohost_config::paths::config_dir())
}

#[napi]
pub fn data_dir() -> Result<String> {
    cohost_config::paths::data_dir().map(text).map_err(fail)
}

/// Replace `file` with `text` through a temporary file and a rename.
#[napi]
pub fn write_file_atomic(file: String, text: String, mode: Option<u32>) -> Result<()> {
    cohost_config::atomic::write_file_atomic(Path::new(&file), &text, mode).map_err(fail)
}

/// Parse a section of the settings (`brain.salience`; the empty string for the whole settings) given as JSON text: `{ok, value, issues}`
/// as JSON text. Absent input is the text `undefined`.
#[napi]
pub fn parse_section(section: String, json: String) -> Result<String> {
    cohost_config::schema::parse_section_json(&section, &json).map_err(fail)
}

/// Parse the emotion map given as JSON text: `{ok, value, issues}` as JSON text.
#[napi]
pub fn parse_expression_map(json: String) -> Result<String> {
    cohost_config::schema::parse_expression_map_json(&json).map_err(fail)
}
