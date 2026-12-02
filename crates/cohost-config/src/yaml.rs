//! Reading YAML text into a JSON value (the settings pipeline's first step, CFG-LOAD-001).

use serde_json::Value;

use crate::schema::engine::number_value;

/// Where a YAML text fails to parse: the line and column, 1-based. The reason is left out on purpose: a parser's message can
/// quote the source line, which may hold a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YamlError {
    pub line: usize,
    pub column: usize,
}

impl YamlError {
    /// The message the pipeline reports (`not valid YAML at line 3, column 5`).
    pub fn message(&self) -> String {
        if self.line == 0 {
            "not valid YAML".to_string()
        } else {
            format!(
                "not valid YAML at line {}, column {}",
                self.line, self.column
            )
        }
    }
}

/// Parse YAML text. An empty text, or one of only comments, is `null`, as in the `yaml` package this replaces.
pub fn parse_yaml(text: &str) -> Result<Value, YamlError> {
    if text
        .lines()
        .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
    {
        return Ok(Value::Null);
    }
    // Read into the YAML value type first: it refuses a key written twice, which the JSON value type would take silently.
    let parsed = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(text).map_err(|e| {
        let (line, column) = e.location().map_or((0, 0), |l| (l.line(), l.column()));
        YamlError { line, column }
    })?;
    convert(&parsed).ok_or(YamlError { line: 0, column: 0 })
}

/// A YAML value as JSON: a number that is not finite (`.inf`, `.nan`) is its marker text, so it stays a number the schema
/// refuses and is never an absent value (CORE-BND-001); a scalar key is written as its text; a key that is a list or a map
/// has no JSON form.
// @spec CORE-BND-001
fn convert(v: &serde_yaml_ng::Value) -> Option<Value> {
    use serde_yaml_ng::Value as Y;
    Some(match v {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(*b),
        Y::Number(n) => n
            .as_i64()
            .map(Value::from)
            .or_else(|| n.as_u64().map(Value::from))
            .unwrap_or_else(|| number_value(n.as_f64().unwrap_or(f64::NAN))),
        Y::String(s) => Value::String(s.clone()),
        Y::Sequence(items) => Value::Array(items.iter().map(convert).collect::<Option<Vec<_>>>()?),
        Y::Mapping(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                let key = match k {
                    Y::String(s) => s.clone(),
                    Y::Bool(b) => b.to_string(),
                    Y::Number(n) => n.to_string(),
                    Y::Null => "null".to_string(),
                    _ => return None,
                };
                out.insert(key, convert(v)?);
            }
            Value::Object(out)
        }
        Y::Tagged(t) => convert(&t.value)?,
    })
}
