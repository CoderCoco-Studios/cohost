//! The projection loader: a unit's settings read from its projection, `settings.json` in the config directory (settings-store
//! STORE-PROJ-002), with the credentials its process received in memory set at their secret paths (CFG-LOAD-001).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::error::{ConfigProblem, CoreError, encode_error};
use crate::paths::config_dir;
use crate::pipeline::{
    ISOLATION_ENV, apply_isolation, coerce_empty_numbers, decode_isolation, get_path, join_path,
    override_path, set_path, unknown_keys_in,
};
use crate::schema::engine::{Issue, parse_node};
use crate::schema::sections::section_node;
use crate::secrets::secret_path_of;
use crate::yaml::parse_yaml;

/// The projection's file name in the config directory.
pub const PROJECTION_FILE: &str = "settings.json";
/// The projection format this build reads.
pub const PROJECTION_FORMAT: i64 = 1;
/// The derived ears listener key: not a secret path, delivered to the `ears` unit alone (CFG-SEC-020).
pub const EARS_VERIFIER_PATH: &str = "ears.http.verifier";

/// The declared sections (CFG-PRES): the dotted paths a projection may hold.
pub const SECTION_PATHS: &[&str] = &[
    "cohost",
    "llm",
    "brain.salience",
    "brain.working_memory_events",
    "brain.working_memory_own_lines",
    "brain.affect",
    "brain.memory",
    "brain.cortex",
    "brain.input_limits",
    "viewer_text",
    "chat",
    "vision",
    "ears",
    "voice",
    "mouth",
    "avatar",
    "renderer",
    "connections",
    "dashboard",
    "stack",
    "network",
    "logging",
    "tools",
];

/// A refinement across sections of the `brain` object, by the key it reports at: it is checked only where the unit holds all the sections it reads.
const CROSS_SECTION: &[(&str, &[&str])] = &[(
    "working_memory_own_lines",
    &[
        "brain.working_memory_events",
        "brain.working_memory_own_lines",
    ],
)];

/// Query parameter names that suggest a credential; a server URL holding one loads with a warning (CFG-SCH-086).
pub const CREDENTIAL_QUERY_NAMES: &[&str] = &[
    "key",
    "token",
    "api_key",
    "apikey",
    "secret",
    "auth",
    "password",
    "access_token",
];

/// A unit's projection as the settings store wrote it.
pub struct Projection {
    pub unit: String,
    pub revision: i64,
    pub sections: Map<String, Value>,
    pub documents: Map<String, Value>,
}

fn not_written(file: &Path, why: &str) -> CoreError {
    let file = file.display().to_string();
    let message = format!(
        "{file} {why}: it is the unit's settings projection, written by the dashboard, cohostctl or the unit runner when they start the unit"
    );
    let mut err = CoreError::new("config", message.clone());
    err.problems.push(ConfigProblem {
        file,
        path: String::new(),
        message,
        kind: "syntax".into(),
    });
    err
}

/// Read and check the projection in `dir`: a missing file, one that is not JSON, one that holds a text with an unpaired
/// surrogate, or one that is not an object with `format` 1, a `unit`, a `revision` and a `sections` object fails with an error
/// naming the file and who writes it.
// @spec CFG-LOAD-007, CFG-LOAD-009
pub fn read_projection(dir: &Path) -> Result<(PathBuf, Projection), CoreError> {
    let file = dir.join(PROJECTION_FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(not_written(&file, "does not exist"));
        }
        Err(e) => return Err(e.into()),
    };
    // The store writes no text with an unpaired surrogate (CFG-SCH-120), so the reader refuses a file that holds one, and says so.
    let raw: Value = serde_json::from_str(&text).map_err(|_| {
        let why = if crate::json_text::is_json_with_unpaired_surrogate(&text) {
            "holds a text with an unpaired UTF-16 surrogate, which no write of the settings store produces"
        } else {
            "is not JSON"
        };
        not_written(&file, why)
    })?;
    let Some(obj) = raw
        .as_object()
        .filter(|o| o.get("format").and_then(Value::as_i64) == Some(PROJECTION_FORMAT))
    else {
        return Err(not_written(
            &file,
            &format!("is not a projection of format {PROJECTION_FORMAT}"),
        ));
    };
    let unit = obj
        .get("unit")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty());
    let revision = obj.get("revision").and_then(|r| {
        r.as_i64()
            .or_else(|| r.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
    });
    let sections = obj.get("sections").and_then(Value::as_object);
    let documents = match obj.get("documents") {
        None => Some(Map::new()),
        Some(Value::Object(d)) => Some(d.clone()),
        Some(_) => None,
    };
    let (Some(unit), Some(revision), Some(sections), Some(documents)) =
        (unit, revision, sections, documents)
    else {
        return Err(not_written(
            &file,
            "is not a whole projection (unit, revision, sections and documents)",
        ));
    };
    Ok((
        file,
        Projection {
            unit: unit.to_string(),
            revision,
            sections: sections.clone(),
            documents,
        },
    ))
}

/// The declared section a dotted path lies in: the longest section path that is the path or a prefix of it.
fn section_of(path: &str) -> Option<&'static str> {
    SECTION_PATHS
        .iter()
        .copied()
        .filter(|s| path == *s || path.starts_with(&format!("{s}.")))
        .max_by_key(|s| s.len())
}

/// A dotted issue path with every all-digit segment written as `[i]`.
pub fn bracket_indexes(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    path.split('.').fold(String::new(), |acc, seg| {
        if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
            format!("{acc}[{seg}]")
        } else if acc.is_empty() {
            seg.to_string()
        } else {
            format!("{acc}.{seg}")
        }
    })
}

/// The `Invalid <file>:` message of a list of problems of one file.
pub fn invalid_message(file: &str, lines: &[(String, String)]) -> String {
    let body: Vec<String> = lines
        .iter()
        .map(|(p, m)| format!("  {}: {m}", if p.is_empty() { "(file)" } else { p }))
        .collect();
    format!("Invalid {file}:\n{}", body.join("\n"))
}

/// What a load takes besides the directory.
#[derive(Default)]
pub struct LoadOptions {
    pub dir: Option<PathBuf>,
    pub unit: Option<String>,
    pub credentials: Map<String, Value>,
    pub isolation: Option<String>,
}

/// A loaded configuration with what the facade needs to guard and log it.
pub struct Loaded {
    pub config: Value,
    pub unit: String,
    pub file: String,
    pub held: Vec<String>,
    pub warnings: Vec<String>,
}

fn issues_to(prefix: &[&str], issues: &[Issue]) -> Vec<(String, String)> {
    issues
        .iter()
        .map(|i| {
            let mut segs: Vec<String> = prefix.iter().map(|s| (*s).to_string()).collect();
            segs.extend(
                join_path(&i.path)
                    .split('.')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            );
            (segs.join("."), i.message.clone())
        })
        .collect()
}

/// A unit's configuration from its projection: each held section with nulls dropped, the isolation overrides that fall in a held
/// section applied, validated with that section's own schema (a refinement across sections only where every section it reads is
/// held), then the delivered credentials set at their secret paths. Credentials and unknown keys are reported as warnings.
// @spec CFG-LOAD-001, CFG-LOAD-003, CFG-LOAD-005, CFG-SCH-086, CFG-SEC-002, CFG-SEC-003, CFG-SEC-016, CFG-SEC-017, CFG-SEC-020, CFG-SEC-021, CFG-ISO-007
pub fn load_config(opts: &LoadOptions) -> Result<Loaded, CoreError> {
    let dir = opts.dir.clone().unwrap_or_else(config_dir);
    let isolation = opts
        .isolation
        .clone()
        .or_else(|| std::env::var(ISOLATION_ENV).ok())
        .unwrap_or_default();
    let (file, projection) = read_projection(&dir)?;
    let file_text = file.display().to_string();
    let unit = projection.unit.clone();
    if let Some(want) = &opts.unit
        && *want != unit
    {
        return Err(not_written(
            &file,
            &format!("is the projection of {unit}, not of {want}"),
        ));
    }

    let mut held: Vec<&str> = Vec::new();
    let mut stray: Vec<String> = Vec::new();
    let mut tree = Map::new();
    for (path, value) in &projection.sections {
        let Some(known) = SECTION_PATHS.iter().find(|s| **s == path) else {
            stray.push(path.clone());
            continue;
        };
        held.push(known);
        if !value.is_null() {
            set_path(&mut tree, path, Some(coerce_empty_numbers(value)));
        }
    }

    let overrides = decode_isolation(Some(&isolation))?;
    let applicable: Vec<(String, String)> = overrides
        .into_iter()
        .filter(|(name, _)| {
            override_path(name)
                .and_then(section_of)
                .is_some_and(|s| held.contains(&s))
        })
        .collect();
    let raw = Value::Object(tree.clone());
    apply_isolation(&mut tree, &applicable);
    let tree_value = Value::Object(tree);

    let mut issues: Vec<(String, String)> = Vec::new();
    let mut out = Map::new();
    let top_level: Vec<&str> = held
        .iter()
        .copied()
        .filter(|s| !s.starts_with("brain."))
        .collect();
    for name in &top_level {
        let node = section_node(name).expect("a declared section is in the schema");
        let input = tree_value
            .get(*name)
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let (value, found) = parse_node(node, Some(&input));
        if found.is_empty() {
            out.insert((*name).to_string(), value.unwrap_or(Value::Null));
        } else {
            issues.extend(issues_to(&[name], &found));
        }
    }
    let held_brain: Vec<&str> = held
        .iter()
        .filter_map(|s| s.strip_prefix("brain."))
        .collect();
    let mut brain = Map::new();
    if !held_brain.is_empty() {
        let node = section_node("brain").expect("brain is in the schema");
        let input = tree_value
            .get("brain")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let (value, found) = parse_node(node, Some(&input));
        if found.is_empty() {
            for sub in &held_brain {
                if let Some(v) = value.as_ref().and_then(|v| v.get(*sub)) {
                    brain.insert((*sub).to_string(), v.clone());
                }
            }
        } else {
            let kept: Vec<Issue> = found
                .into_iter()
                .filter(|i| {
                    let Some(crate::schema::engine::Seg::Key(sub)) = i.path.first() else {
                        return false;
                    };
                    let reads = if i.path.len() == 1 {
                        CROSS_SECTION
                            .iter()
                            .find(|(k, _)| k == sub)
                            .map(|(_, r)| *r)
                    } else {
                        None
                    };
                    held_brain.contains(&sub.as_str())
                        && reads.is_none_or(|r| r.iter().all(|s| held.contains(s)))
                })
                .collect();
            issues.extend(issues_to(&["brain"], &kept));
            if kept.is_empty() {
                for sub in &held_brain {
                    let node = section_node(&format!("brain.{sub}"))
                        .expect("a declared brain section is in the schema");
                    let (value, _) =
                        parse_node(node, get_path(&tree_value, &format!("brain.{sub}")));
                    if let Some(v) = value {
                        brain.insert((*sub).to_string(), v);
                    }
                }
            }
        }
    }
    if !issues.is_empty() {
        let mut message = invalid_message(&file_text, &issues);
        if !applicable.is_empty() {
            message.push_str(&format!(
                "\n\n({ISOLATION_ENV} overrides applied: {})",
                applicable
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let mut err = CoreError::new("config", message);
        err.problems = issues
            .iter()
            .map(|(p, m)| ConfigProblem {
                file: file_text.clone(),
                path: bracket_indexes(p),
                message: m.clone(),
                kind: "schema".into(),
            })
            .collect();
        return Err(err);
    }
    out.insert("brain".into(), Value::Object(brain.clone()));

    let mut warnings = Vec::new();
    let mut unknown: Vec<String> = stray;
    for s in &top_level {
        if let (Some(r), Some(node)) = (raw.get(*s), section_node(s)) {
            unknown.extend(unknown_keys_in(r, node, s));
        }
    }
    for s in &held_brain {
        if let (Some(r), Some(node)) = (
            get_path(&raw, &format!("brain.{s}")),
            section_node(&format!("brain.{s}")),
        ) {
            unknown.extend(unknown_keys_in(r, node, &format!("brain.{s}")));
        }
    }
    if !unknown.is_empty() {
        warnings.push(format!(
            "[config] {file_text}: ignoring unknown keys: {}",
            unknown.join(", ")
        ));
    }
    if held.contains(&"tools")
        && let Some(Value::Object(servers)) = out.get("tools").and_then(|t| t.get("servers"))
    {
        for (name, server) in servers {
            let mut names: Vec<String> = Vec::new();
            if let Some(url) = server
                .get("url")
                .and_then(Value::as_str)
                .and_then(|u| url::Url::parse(u).ok())
            {
                for (k, _) in url.query_pairs() {
                    if CREDENTIAL_QUERY_NAMES.contains(&k.as_ref())
                        && !names.iter().any(|n| *n == k)
                    {
                        names.push(k.to_string());
                    }
                }
            }
            if !names.is_empty() {
                warnings.push(format!(
                        "[config] {file_text}: tools.servers.{name}.url has a query parameter that looks like a credential ({}); its value is not shown: put the credential in tools.servers.{name}.token",
                        names.join(", ")
                    ));
            }
        }
    }

    for (path, value) in &opts.credentials {
        if path == EARS_VERIFIER_PATH {
            if !held.contains(&"ears") {
                warnings.push(format!("[config] ignoring {path}: it is delivered to ears alone, and the projection of {unit} holds no ears section"));
            } else if value.as_str().is_some_and(|v| {
                v.len() == 64
                    && v.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            }) {
                set_path(&mut out, path, Some(value.clone()));
            } else {
                warnings.push(format!("[config] ignoring {path}: it is not 64 lowercase hex digits, so the ears audio listener has no key"));
            }
            continue;
        }
        let Some(text) = value.as_str().filter(|t| !t.is_empty()) else {
            continue;
        };
        let pattern = secret_path_of(path);
        let section = section_of(path);
        if pattern.is_none() || section.is_none_or(|s| !held.contains(&s)) {
            warnings.push(format!("[config] ignoring the delivered credential {path}: it is not a credential of a section {unit} holds"));
            continue;
        }
        let segs: Vec<&str> = path.split('.').collect();
        if pattern.is_some_and(|p| p.contains('*')) {
            let parent = segs[..segs.len() - 1].join(".");
            let out_value = Value::Object(out.clone());
            if !get_path(&out_value, &parent).is_some_and(Value::is_object) {
                warnings.push(format!("[config] ignoring the delivered credential {path}: {parent} is not in the settings"));
                continue;
            }
        }
        set_path(&mut out, path, Some(Value::String(text.to_string())));
    }

    Ok(Loaded {
        config: Value::Object(out),
        unit,
        file: file_text,
        held: held.iter().map(|s| (*s).to_string()).collect(),
        warnings,
    })
}

impl Loaded {
    /// `{config, unit, file, held, warnings}` as JSON text.
    pub fn to_json(&self) -> String {
        json!({"config": self.config, "unit": self.unit, "file": self.file, "held": self.held, "warnings": self.warnings}).to_string()
    }
}

/// The `personality` document of the projection in `dir`.
// @spec CFG-USR-001
pub fn load_personality(dir: &Path) -> Result<String, CoreError> {
    let (file, projection) = read_projection(dir)?;
    match projection.documents.get("personality") {
        Some(Value::String(text)) => Ok(text.clone()),
        _ => Err(CoreError::new(
            "plain",
            format!(
                "{}: the projection of {} holds no personality document; declare it in the unit's documents list",
                file.display(),
                projection.unit
            ),
        )),
    }
}

/// The `expressions` document of the projection in `dir`, read and validated; an absent document is an empty map.
// @spec CFG-USR-002
pub fn load_expressions(dir: &Path) -> Result<Value, CoreError> {
    let (file, projection) = read_projection(dir)?;
    let input = projection
        .documents
        .get("expressions")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let parsed = crate::schema::parse_expression_map(Some(&input));
    if parsed.issues.is_empty() {
        return Ok(parsed.value.unwrap_or(Value::Null));
    }
    let mut lines = Vec::new();
    for i in &parsed.issues {
        let rest = join_path(&i.path);
        lines.push((
            if rest.is_empty() {
                "expressions".to_string()
            } else {
                format!("expressions.{rest}")
            },
            i.message.clone(),
        ));
    }
    Err(CoreError::new(
        "plain",
        invalid_message(&file.display().to_string(), &lines),
    ))
}

/// The JSON of a failure, for a caller that has no `CoreError` to hand.
pub fn error_json(err: &CoreError) -> String {
    encode_error(&err.kind, &err.message, err.code.as_deref(), &err.problems)
}

/// Parse YAML text as the settings' first pipeline step does, for a caller that wants only the tree.
pub fn parse_yaml_value(text: &str) -> Result<Value, CoreError> {
    parse_yaml(text).map_err(|e| CoreError::new("yaml", e.message()))
}
