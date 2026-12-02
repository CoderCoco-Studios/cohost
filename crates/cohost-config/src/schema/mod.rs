//! The settings schema (native-core CORE-SCH-001): one Rust definition of every key with its type, default, bounds and rules,
//! a validation engine that gives the same normalized value and the same problem list as the zod schema it replaces
//! (CORE-SCH-005), and the generators of the JSON Schema and the TypeScript types (CORE-SCH-002).

pub mod emit;
pub mod engine;
pub mod js_regex;
pub mod lan;
pub mod node;
pub mod sections;

pub use engine::{Issue, Seg, parse_node};
pub use node::Node;

use crate::error::CoreError;
use serde_json::{Value, json};

/// The result of parsing one section: the normalized value (absent when the section was absent and optional) and the problems.
pub struct ParseResult {
    pub value: Option<Value>,
    pub issues: Vec<Issue>,
}

impl ParseResult {
    /// `{ok, value?, issues}` as JSON text; each issue is `{code, path, message}`.
    pub fn to_json(&self) -> String {
        let issues: Vec<Value> = self
            .issues
            .iter()
            .map(|i| json!({"code": i.code, "path": i.path.iter().map(Seg::to_json).collect::<Vec<_>>(), "message": i.message}))
            .collect();
        let mut out = json!({"ok": self.issues.is_empty(), "issues": issues});
        if let Some(v) = &self.value {
            out["value"] = v.clone();
        }
        out.to_string()
    }
}

/// The schema node of a section: the dotted path (`brain.salience`), or the empty path for the whole settings.
pub fn node_for(section: &str) -> Result<&'static Node, CoreError> {
    if section.is_empty() {
        return Ok(sections::config_schema());
    }
    sections::section_node(section).ok_or_else(|| {
        CoreError::new(
            "unknown-section",
            format!("the settings schema has no section {section}"),
        )
    })
}

/// Parse `input` as the section `section` (absent input is `None`): the normalized value and the problems (CORE-SCH-005).
pub fn parse_section(section: &str, input: Option<&Value>) -> Result<ParseResult, CoreError> {
    let node = node_for(section)?;
    let (value, issues) = parse_node(node, input);
    Ok(ParseResult { value, issues })
}

/// Parse `input` as the emotion map.
pub fn parse_expression_map(input: Option<&Value>) -> ParseResult {
    let (value, issues) = parse_node(sections::expression_map_schema(), input);
    ParseResult { value, issues }
}

fn parse_json_input(text: &str) -> Result<Option<Value>, CoreError> {
    if text == "undefined" {
        return Ok(None);
    }
    serde_json::from_str(text)
        .map(Some)
        .map_err(|e| CoreError::new("invalid-json", format!("not JSON: {e}")))
}

/// `parse_section` over JSON text (the text `undefined` is absent input), giving the result as JSON text: the form the wrapper exposes.
pub fn parse_section_json(section: &str, json: &str) -> Result<String, CoreError> {
    let input = parse_json_input(json)?;
    parse_section(section, input.as_ref()).map(|r| r.to_json())
}

/// `parse_expression_map` over JSON text, giving the result as JSON text.
pub fn parse_expression_map_json(json: &str) -> Result<String, CoreError> {
    let input = parse_json_input(json)?;
    Ok(parse_expression_map(input.as_ref()).to_json())
}
