//! The functions the napi wrapper exposes, over JSON text: each takes and returns text and fails with a `CoreError` (CORE-BND-001).
//! The wrapper only converts between napi values and these.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::error::CoreError;
use crate::pipeline::{self, Overrides};
use crate::projection::{self, LoadOptions};

use crate::json_text::parse;

fn object(text: &str) -> Result<Map<String, Value>, CoreError> {
    match parse(text)? {
        Value::Object(m) => Ok(m),
        _ => Err(CoreError::new("invalid-json", "expected a JSON object")),
    }
}

fn overrides(text: &str) -> Result<Overrides, CoreError> {
    Ok(object(text)?
        .into_iter()
        .map(|(k, v)| (k, v.as_str().unwrap_or("").to_string()))
        .collect())
}

/// `{dir, unit?, credentials?, isolation?}` as JSON text, the result `{config, unit, file, held, warnings}` as JSON text.
pub fn load_config(opts: &str) -> Result<String, CoreError> {
    let o = object(opts)?;
    let options = LoadOptions {
        dir: o
            .get("dir")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or_else(|| CoreError::new("invalid-json", "expected a `dir` string"))?,
        unit: o.get("unit").and_then(Value::as_str).map(str::to_string),
        credentials: o
            .get("credentials")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        isolation: o
            .get("isolation")
            .and_then(Value::as_str)
            .map(str::to_string),
    };
    projection::load_config(&options).map(|l| l.to_json())
}

/// `{file, projection: {unit, revision, sections, documents}}` as JSON text.
pub fn read_projection(dir: &str) -> Result<String, CoreError> {
    let (file, p) = projection::read_projection(Path::new(dir))?;
    Ok(json!({"file": file.display().to_string(), "projection": {"format": projection::PROJECTION_FORMAT, "unit": p.unit, "revision": p.revision, "sections": p.sections, "documents": p.documents}}).to_string())
}

pub fn load_personality(dir: &str) -> Result<String, CoreError> {
    projection::load_personality(Path::new(dir))
}

/// The emotion map of the projection, as JSON text.
pub fn load_expressions(dir: &str) -> Result<String, CoreError> {
    projection::load_expressions(Path::new(dir)).map(|v| v.to_string())
}

/// The YAML pipeline: `secrets` and `overrides` are JSON objects; the result is the pipeline's JSON.
pub fn parse_config_text(
    text: &str,
    secrets: &str,
    overrides_json: &str,
) -> Result<String, CoreError> {
    Ok(
        pipeline::parse_config_text(text, &object(secrets)?, &overrides(overrides_json)?)
            .to_string(),
    )
}

/// A `COHOST_ISOLATION` value (or the process's own when `None`) as a JSON object of override name to value.
pub fn decode_isolation(value: Option<String>) -> Result<String, CoreError> {
    let decoded = pipeline::decode_isolation(value.as_deref())?;
    Ok(Value::Object(
        decoded
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect(),
    )
    .to_string())
}

pub fn encode_isolation(overrides_json: &str) -> Result<String, CoreError> {
    pipeline::encode_isolation(&overrides(overrides_json)?)
}

/// `[{name, key}]` as JSON text.
pub fn isolation_overridden_keys(value: Option<String>) -> String {
    let value = value.or_else(|| std::env::var(pipeline::ISOLATION_ENV).ok());
    Value::Array(
        pipeline::isolation_overridden_keys(value.as_deref())
            .into_iter()
            .map(|(name, key)| json!({"name": name, "key": key}))
            .collect(),
    )
    .to_string()
}

/// `[{path, message}]` as JSON text.
pub fn placeholder_issues(raw: &str) -> Result<String, CoreError> {
    let issues = pipeline::placeholder_issues(&parse(raw)?, "");
    Ok(Value::Array(
        issues
            .into_iter()
            .map(|i| json!({"path": i.path, "message": i.message}))
            .collect(),
    )
    .to_string())
}

pub fn coerce_empty_numbers(raw: &str) -> Result<String, CoreError> {
    Ok(pipeline::coerce_empty_numbers(&parse(raw)?).to_string())
}

pub fn unit_settings() -> String {
    crate::units::unit_settings_json().to_string()
}

/// YAML text as JSON text, or the failure's position as a `yaml` error.
pub fn parse_yaml(text: &str) -> Result<String, CoreError> {
    projection::parse_yaml_value(text).map(|v| v.to_string())
}

fn data_of(data: Option<String>) -> Result<PathBuf, CoreError> {
    data.map_or_else(crate::paths::data_dir, |d| Ok(PathBuf::from(d)))
}

/// The destinations of a configuration (JSON text) given the services' default addresses `{tts, stt, ollama}`, as a JSON array.
pub fn egress_destinations(config: &str, urls: &str) -> Result<String, CoreError> {
    let u = object(urls)?;
    let get = |k: &str| u.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let service_urls = crate::egress::ServiceUrls {
        tts: get("tts"),
        stt: get("stt"),
        ollama: get("ollama"),
    };
    Ok(Value::Array(crate::egress::egress_destinations(
        &parse(config)?,
        &service_urls,
    ))
    .to_string())
}

/// Whether `host` lies off the LAN given the `network.lan` entries (a JSON array of strings).
pub fn off_lan_host(host: &str, lan: &str) -> Result<bool, CoreError> {
    let entries: Vec<String> = match parse(lan)? {
        Value::Array(a) => a
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => return Err(CoreError::new("invalid-json", "expected a JSON array")),
    };
    Ok(crate::egress::off_lan_host(host, &entries))
}

pub fn ollama_models(config: &str) -> Result<String, CoreError> {
    Ok(crate::models::ollama_models(&parse(config)?).to_string())
}

pub fn outbox_path(data: Option<String>) -> Result<String, CoreError> {
    Ok(crate::outbox::outbox_path(&data_of(data)?)
        .display()
        .to_string())
}

/// Writes the outbox from the two texts, each given as the JSON text of its text, so an unpaired UTF-16 surrogate in either reaches
/// the crate as its marker and is refused (STORE-OUT-003).
// @spec STORE-OUT-003
pub fn write_personality_outbox(
    read_text: &str,
    text: &str,
    data: Option<String>,
) -> Result<String, CoreError> {
    let string = |json: &str| match parse(json)? {
        Value::String(s) => Ok(s),
        _ => Err(CoreError::new("invalid-json", "expected a JSON string")),
    };
    crate::outbox::write_personality_outbox(&string(read_text)?, &string(text)?, &data_of(data)?)
        .map(|p| p.display().to_string())
}

/// The outbox as JSON text `{base, text}`, or the text `undefined` when there is none.
pub fn read_personality_outbox(
    data: Option<String>,
    file: Option<String>,
) -> Result<String, CoreError> {
    let data = data_of(data)?;
    let file = file.map_or_else(|| crate::outbox::outbox_path(&data), PathBuf::from);
    Ok(crate::outbox::read_personality_outbox(&file)?
        .map_or_else(|| "undefined".to_string(), |v| v.to_string()))
}

/// The presentation table as JSON text.
pub fn presentation() -> String {
    crate::presentation::presentation().to_string()
}

fn strings(text: &str) -> Result<Vec<String>, CoreError> {
    match parse(text)? {
        Value::Array(a) => Ok(a
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()),
        _ => Err(CoreError::new("invalid-json", "expected a JSON array")),
    }
}

pub fn section_json_schema(section: &str) -> Result<String, CoreError> {
    crate::editor::section_json_schema(section).map(|v| v.to_string())
}

pub fn section_key_paths(section: &str) -> Result<String, CoreError> {
    crate::editor::section_key_paths(section).map(|v| json!(v).to_string())
}

pub fn section_presentation(section: &str) -> Result<String, CoreError> {
    crate::editor::section_presentation(section).map(|v| v.to_string())
}

pub fn section_secrets(section: &str) -> Result<String, CoreError> {
    crate::editor::section_secrets(section).map(|v| json!(v).to_string())
}

pub fn read_section(
    tree: &str,
    section: &str,
    secrets_set: &str,
    running: &str,
) -> Result<String, CoreError> {
    crate::editor::read_section(
        &parse(tree)?,
        section,
        &strings(secrets_set)?,
        &object(running)?,
    )
    .map(|v| v.to_string())
}

pub fn apply_section(
    tree: &str,
    section: &str,
    values: &str,
    remove: &str,
    secrets_set: &str,
    running: &str,
) -> Result<String, CoreError> {
    crate::editor::apply_section(
        &parse(tree)?,
        section,
        &object(values)?,
        &strings(remove)?,
        &strings(secrets_set)?,
        &object(running)?,
    )
    .map(|v| v.to_string())
}

pub fn path_segments(path: &str) -> String {
    Value::Array(crate::editor::path_segments(path)).to_string()
}

pub fn input_value(path: &str, input: &str) -> String {
    crate::editor::input_value(path, input).to_string()
}

/// A JSON value as YAML text in the style of the `yaml` package.
pub fn dump_yaml(value: &str) -> Result<String, CoreError> {
    Ok(crate::yaml::dump_yaml(&parse(value)?))
}

/// Whether the settings schema has a section at the dotted path (the empty path is the whole settings).
pub fn section_exists(path: &str) -> bool {
    path.is_empty() || crate::schema::sections::section_node(path).is_some()
}

/// The keys of a settings tree (JSON text) that the schema does not define, as a JSON array of dotted paths.
pub fn unknown_keys_of_config(raw: &str) -> Result<String, CoreError> {
    let node = crate::schema::sections::config_schema();
    Ok(json!(crate::pipeline::unknown_keys_in(&parse(raw)?, node, "")).to_string())
}
