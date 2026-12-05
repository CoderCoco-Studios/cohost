//! The presentation table: everything the Settings screen needs to name and explain a setting, beside the schema it describes
//! (CFG-PRES-001 and following). Data only, kept as JSON in `presentation.json`; the tests fail when a section or key of the
//! schema has no entry here, or an entry here names something the schema does not have.

use serde_json::Value;
use std::sync::OnceLock;

/// The table as written: `{groups, sectionPaths, sections, keys}`.
pub fn presentation() -> &'static Value {
    static TABLE: OnceLock<Value> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("presentation.json")).expect("presentation.json is JSON")
    })
}

/// The declared sections' dotted paths, in screen order.
pub fn section_paths() -> Vec<&'static str> {
    presentation()["sectionPaths"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}
