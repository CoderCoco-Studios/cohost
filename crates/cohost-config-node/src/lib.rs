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

/// The configuration directory of a process whose arguments after its script are `args` (CFG-DIR-001, CFG-DIR-008 to CFG-DIR-010).
#[napi]
pub fn config_dir(args: Vec<String>) -> Result<String> {
    cohost_config::paths::config_dir(&args)
        .map(text)
        .map_err(fail)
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

use cohost_config::json_api as api;

#[napi]
pub fn load_config(opts: String) -> Result<String> {
    api::load_config(&opts).map_err(fail)
}

#[napi]
pub fn read_projection(dir: String) -> Result<String> {
    api::read_projection(&dir).map_err(fail)
}

#[napi]
pub fn load_personality(dir: String) -> Result<String> {
    api::load_personality(&dir).map_err(fail)
}

#[napi]
pub fn load_expressions(dir: String) -> Result<String> {
    api::load_expressions(&dir).map_err(fail)
}

#[napi]
pub fn parse_config_text(text: String, secrets: String, overrides: String) -> Result<String> {
    api::parse_config_text(&text, &secrets, &overrides).map_err(fail)
}

#[napi]
pub fn decode_isolation(value: Option<String>) -> Result<String> {
    api::decode_isolation(value).map_err(fail)
}

#[napi]
pub fn encode_isolation(overrides: String) -> Result<String> {
    api::encode_isolation(&overrides).map_err(fail)
}

#[napi]
pub fn isolation_overridden_keys(value: Option<String>) -> String {
    api::isolation_overridden_keys(value)
}

#[napi]
pub fn placeholder_issues(raw: String) -> Result<String> {
    api::placeholder_issues(&raw).map_err(fail)
}

#[napi]
pub fn coerce_empty_numbers(raw: String) -> Result<String> {
    api::coerce_empty_numbers(&raw).map_err(fail)
}

#[napi]
pub fn unit_settings() -> String {
    api::unit_settings()
}

#[napi]
pub fn parse_yaml(text: String) -> Result<String> {
    api::parse_yaml(&text).map_err(fail)
}

#[napi]
pub fn secret_path_matches(path: String, pattern: String) -> bool {
    cohost_config::secrets::secret_path_matches(&path, &pattern)
}

#[napi]
pub fn secret_path_of(path: String) -> Option<String> {
    cohost_config::secrets::secret_path_of(&path).map(str::to_string)
}

#[napi]
pub fn is_secret_prefix(path: String) -> bool {
    cohost_config::secrets::is_secret_prefix(&path)
}

#[napi]
pub fn units_reading_section(section: String) -> Vec<String> {
    cohost_config::units::units_reading_section(&section)
        .into_iter()
        .map(str::to_string)
        .collect()
}

#[napi]
pub fn egress_destinations(config: String, urls: String) -> Result<String> {
    api::egress_destinations(&config, &urls).map_err(fail)
}

#[napi]
pub fn off_lan_host(host: String, lan: String) -> Result<bool> {
    api::off_lan_host(&host, &lan).map_err(fail)
}

#[napi]
pub fn is_lan_entry(entry: String) -> bool {
    cohost_config::egress::is_lan_entry(&entry)
}

#[napi]
pub fn ollama_models(config: String) -> Result<String> {
    api::ollama_models(&config).map_err(fail)
}

#[napi]
pub fn sha256_hex(text: String) -> String {
    cohost_config::outbox::sha256_hex(&text)
}

#[napi]
pub fn outbox_path(data: Option<String>) -> Result<String> {
    api::outbox_path(data).map_err(fail)
}

/// Writes the outbox from the two texts, each given as the JSON text of its text (CORE-BND-001, STORE-OUT-003).
#[napi]
pub fn write_personality_outbox(
    read_text: String,
    text: String,
    data: Option<String>,
) -> Result<String> {
    api::write_personality_outbox(&read_text, &text, data).map_err(fail)
}

#[napi]
pub fn read_personality_outbox(data: Option<String>, file: Option<String>) -> Result<String> {
    api::read_personality_outbox(data, file).map_err(fail)
}

#[napi]
pub fn presentation() -> String {
    api::presentation()
}

#[napi]
pub fn section_json_schema(section: String) -> Result<String> {
    api::section_json_schema(&section).map_err(fail)
}

#[napi]
pub fn section_key_paths(section: String) -> Result<String> {
    api::section_key_paths(&section).map_err(fail)
}

#[napi]
pub fn section_presentation(section: String) -> Result<String> {
    api::section_presentation(&section).map_err(fail)
}

#[napi]
pub fn section_secrets(section: String) -> Result<String> {
    api::section_secrets(&section).map_err(fail)
}

#[napi]
pub fn read_section(
    tree: String,
    section: String,
    secrets_set: String,
    running: String,
) -> Result<String> {
    api::read_section(&tree, &section, &secrets_set, &running).map_err(fail)
}

#[napi]
pub fn apply_section(
    tree: String,
    section: String,
    values: String,
    remove: String,
    secrets_set: String,
    running: String,
) -> Result<String> {
    api::apply_section(&tree, &section, &values, &remove, &secrets_set, &running).map_err(fail)
}

#[napi]
pub fn path_segments(path: String) -> String {
    api::path_segments(&path)
}

#[napi]
pub fn reset_path_of(path: String) -> String {
    cohost_config::editor::reset_path_of(&path).to_string()
}

#[napi]
pub fn can_set_key(path: String) -> bool {
    cohost_config::editor::can_set_key(&path)
}

#[napi]
pub fn input_value(path: String, input: String) -> String {
    api::input_value(&path, &input)
}

#[napi]
pub fn dump_yaml(value: String) -> Result<String> {
    api::dump_yaml(&value).map_err(fail)
}

#[napi]
pub fn section_exists(path: String) -> bool {
    api::section_exists(&path)
}

#[napi]
pub fn unknown_keys_of_config(raw: String) -> Result<String> {
    api::unknown_keys_of_config(&raw).map_err(fail)
}
