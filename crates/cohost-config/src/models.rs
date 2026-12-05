//! The local Ollama models a configuration needs (CFG-MODEL-001).

use serde_json::{Value, json};

/// The settings sections `ollama_models` reads: the `models` container's projection holds exactly these (STORE-PROJ-005).
// @spec STORE-PROJ-005
pub const OLLAMA_MODEL_SECTIONS: [&str; 6] = [
    "llm",
    "vision",
    "brain.memory",
    "brain.salience",
    "brain.affect",
    "brain.cortex",
];

fn text<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    path.iter()
        .try_fold(v, |o, k| o.get(*k))
        .and_then(Value::as_str)
}

/// Which Ollama models this config needs: `required` holds `llm.model`, `llm.embed_model` and `vision.model` while their provider is
/// `ollama` (an empty vision model is none); `optional` holds the model of each hook of `kind: llm` whose provider, its own or the
/// inherited `llm.provider`, is `ollama`, an unset hook model meaning `llm.model`. Neither list repeats a name, and `optional` leaves
/// out names `required` holds.
// @spec CFG-MODEL-001
pub fn ollama_models(config: &Value) -> Value {
    let mut required: Vec<String> = Vec::new();
    let push = |list: &mut Vec<String>, name: &str| {
        if !list.iter().any(|n| n == name) {
            list.push(name.to_string());
        }
    };
    let llm_provider = text(config, &["llm", "provider"]).unwrap_or("");
    let llm_model = text(config, &["llm", "model"]).unwrap_or("");
    if llm_provider == "ollama" {
        push(&mut required, llm_model);
    }
    if text(config, &["brain", "memory", "embedder"]) == Some("ollama") {
        push(
            &mut required,
            text(config, &["llm", "embed_model"]).unwrap_or(""),
        );
    }
    if text(config, &["vision", "provider"]) == Some("ollama")
        && let Some(model) = text(config, &["vision", "model"]).filter(|m| !m.is_empty())
    {
        push(&mut required, model);
    }
    let hooks = [
        ["brain", "salience", "module"].as_slice(),
        &["brain", "affect", "module"],
        &["brain", "cortex", "critic"],
        &["brain", "memory", "notes", "capture"],
        &["brain", "memory", "notes", "consolidator"],
    ];
    let mut optional: Vec<String> = Vec::new();
    for path in hooks {
        let Some(hook) = path.iter().try_fold(config, |o, k| o.get(*k)) else {
            continue;
        };
        if text(hook, &["kind"]) != Some("llm") {
            continue;
        }
        if text(hook, &["llm", "provider"]).unwrap_or(llm_provider) != "ollama" {
            continue;
        }
        let model = text(hook, &["llm", "model"]).unwrap_or(llm_model);
        if !required.iter().any(|n| n == model) {
            push(&mut optional, model);
        }
    }
    json!({"required": required, "optional": optional})
}
