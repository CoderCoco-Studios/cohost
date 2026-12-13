//! Export and import of the store (STORE-IO-001 to -004, -006; STORE-DB-011; STORE-TASK-006): one YAML document with the settings, the
//! documents and, under a passphrase, the credentials sealed with AES-256-GCM.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cohost_config::secrets::secret_path_of;
use cohost_config::yaml::{dump_yaml, parse_yaml};
use serde_json::{Map, Value, json};

use crate::error::{StoreError, StoreIssue};
use crate::keys::{Key, Sealed, open as open_sealed, seal};
use crate::recovery::move_damaged_aside;
use crate::store::{
    Store, StoreChange, StoreOptions, WriteOptions, WriteResult, split_settings, text_issue,
};

/// The scrypt parameters of an export's passphrase key (STORE-IO-002).
pub const EXPORT_N: u64 = 131_072;
pub const EXPORT_R: u64 = 8;
pub const EXPORT_P: u64 = 1;
/// The memory an export's key derivation may take.
pub const EXPORT_MAXMEM: u64 = 256 * 1024 * 1024;
/// The shortest passphrase an export of credentials takes.
pub const MIN_PASSPHRASE_LENGTH: usize = 12;

type Doc = Map<String, Value>;

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The `secrets` block of an export: the key derivation and each credential sealed under it.
#[derive(Clone, Debug)]
pub struct ExportSecrets {
    pub kdf: Doc,
    pub values: Doc,
}

fn derive_key(passphrase: &str, salt: &[u8], n: u64, r: u32, p: u32) -> Result<Key, StoreError> {
    let out = crate::token::scrypt_hash(passphrase, salt, n, r, p)?;
    Key::try_from(out.as_slice())
        .map_err(|_| StoreError::new("usage", "the derived key is not 32 bytes"))
}

/// Refuses a passphrase too short for an export with credentials (STORE-IO-008): fewer than `MIN_PASSPHRASE_LENGTH` characters. The
/// message never includes the passphrase. `export_store` checks it before it reads anything, so a refused export returns no text,
/// whoever asked for it.
// @spec STORE-IO-008
pub fn check_export_passphrase(passphrase: &str) -> Result<(), StoreError> {
    if passphrase.encode_utf16().count() < MIN_PASSPHRASE_LENGTH {
        return Err(StoreError::new(
            "usage",
            format!("the passphrase must be at least {MIN_PASSPHRASE_LENGTH} characters long"),
        ));
    }
    Ok(())
}

/// The export format (STORE-IO-001, -002): one YAML document with `cohost_export: 1`, the stored settings nested as the schema nests
/// them, the personality and the emotion map; with a passphrase also `secrets`, each value sealed under a scrypt key with the path as
/// associated data, written `enc1:<nonce>.<ciphertext and tag>`. Without one, a comment lists the secret paths that are set and no value.
/// The token verifier and the generated keys are never exported.
// @spec STORE-IO-001, STORE-IO-002, STORE-IO-008
pub fn export_store(store: &Store, passphrase: Option<&str>) -> Result<String, StoreError> {
    if let Some(pass) = passphrase {
        check_export_passphrase(pass)?;
    }
    let mut doc = Map::new();
    doc.insert("cohost_export".into(), json!(1));
    doc.insert("settings".into(), Value::Object(store.settings_tree()?));
    if let Some(p) = store.personality()? {
        doc.insert("personality".into(), Value::String(p));
    }
    if let Some(e) = store.expressions_raw()? {
        doc.insert("expressions".into(), e);
    }
    if let Some(pass) = passphrase {
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt)
            .map_err(|e| StoreError::new("io", format!("no randomness: {e}")))?;
        let key = derive_key(pass, &salt, EXPORT_N, EXPORT_R as u32, EXPORT_P as u32)?;
        let mut values = Map::new();
        for (path, value) in store.secret_values()? {
            let s = seal(&key, path.as_bytes(), value.as_bytes())?;
            let mut body = s.ciphertext.clone();
            body.extend_from_slice(&s.tag);
            values.insert(
                path,
                Value::String(format!("enc1:{}.{}", b64(&s.nonce), b64(&body))),
            );
        }
        let kdf = json!({"alg": "scrypt", "N": EXPORT_N, "r": EXPORT_R, "p": EXPORT_P, "maxmem": EXPORT_MAXMEM, "salt": b64(&salt)});
        doc.insert("secrets".into(), json!({"kdf": kdf, "values": values}));
        return Ok(dump_yaml(&Value::Object(doc)));
    }
    let set = store.secret_paths()?;
    let listed = if set.is_empty() {
        "none".to_string()
    } else {
        set.join(", ")
    };
    Ok(format!(
        "# Credentials set in the store, not exported (export them with --secrets): {listed}\n{}",
        dump_yaml(&Value::Object(doc))
    ))
}

/// What an import replaces: each part present is replaced whole; an absent part is left as it is.
#[derive(Clone, Default)]
pub struct ImportPlan {
    /// Every section, replacing the stored ones.
    pub sections: Option<Doc>,
    /// `Some(None)` removes the personality.
    pub personality: Option<Option<String>>,
    /// The emotion map; `Value::Null` removes it.
    pub expressions: Option<Value>,
    /// Credentials in plaintext, replacing every stored one.
    pub secrets: Option<BTreeMap<String, String>>,
    /// Credentials still sealed under a passphrase (an export's `secrets`), opened by `open_secrets`.
    pub sealed: Option<ExportSecrets>,
    /// Notes that are not problems: values dropped from the settings, paths in a secrets part that are not credentials.
    pub notes: Vec<String>,
}

fn issue(path: &str, message: impl Into<String>) -> StoreIssue {
    StoreIssue {
        path: path.into(),
        message: message.into(),
    }
}

/// The parse of a YAML text, or an issue naming where it fails (never quoting the source line, which may hold a credential).
fn yaml_of(text: &str, what: &str) -> Result<Value, StoreIssue> {
    parse_yaml(text).map_err(|e| issue(what, e.message()))
}

fn settings_part(tree: &Value, plan: &mut ImportPlan, issues: &mut Vec<StoreIssue>) {
    let split = split_settings(tree);
    issues.extend(split.issues);
    plan.sections = Some(split.sections);
    for p in split.credentials {
        plan.notes.push(format!("{p}: a credential in the settings, not imported as a setting (import it with --secrets)"));
    }
}

/// Reads an export (STORE-IO-003): the whole store, so a part it does not hold is removed by the import. A text that holds an unpaired
/// UTF-16 surrogate is an issue of the file, and nothing is planned from it (STORE-IO-007).
// @spec STORE-IO-003, STORE-IO-007
pub fn read_export(text: &str) -> (ImportPlan, Vec<StoreIssue>) {
    let mut plan = ImportPlan::default();
    let mut issues = Vec::new();
    if let Some(i) = text_issue("(file)", text) {
        return (plan, vec![i]);
    }
    let doc = match yaml_of(text, "(file)") {
        Ok(d) => d,
        Err(i) => return (plan, vec![i]),
    };
    let Some(map) = doc
        .as_object()
        .filter(|m| m.get("cohost_export") == Some(&json!(1)))
    else {
        return (
            plan,
            vec![issue(
                "cohost_export",
                "not a cohost export (cohost_export: 1)",
            )],
        );
    };
    for k in map.keys() {
        if ![
            "cohost_export",
            "settings",
            "personality",
            "expressions",
            "secrets",
        ]
        .contains(&k.as_str())
        {
            issues.push(issue(k, "not part of the export format"));
        }
    }
    let empty = json!({});
    settings_part(
        map.get("settings")
            .filter(|v| !v.is_null())
            .unwrap_or(&empty),
        &mut plan,
        &mut issues,
    );
    match map.get("personality") {
        None | Some(Value::Null) => plan.personality = Some(None),
        Some(Value::String(s)) => plan.personality = Some(Some(s.clone())),
        Some(_) => {
            issues.push(issue("personality", "must be text"));
            plan.personality = Some(None);
        }
    }
    plan.expressions = Some(map.get("expressions").cloned().unwrap_or(Value::Null));
    if let Some(s) = map.get("secrets").filter(|v| !v.is_null()) {
        let kdf = s.get("kdf").and_then(Value::as_object);
        let values = s.get("values").and_then(Value::as_object);
        match (kdf, values) {
            (Some(k), Some(v))
                if k.get("alg").and_then(Value::as_str) == Some("scrypt")
                    && k.get("salt").is_some_and(Value::is_string) =>
            {
                plan.sealed = Some(ExportSecrets {
                    kdf: k.clone(),
                    values: v.clone(),
                });
            }
            _ => issues.push(issue(
                "secrets",
                "must hold kdf (scrypt with a salt) and values",
            )),
        }
    }
    (plan, issues)
}

/// The texts of an import given as parts (STORE-IO-004): any of the settings, the personality, the expressions and the secrets.
#[derive(Clone, Debug, Default)]
pub struct ImportParts {
    pub settings: Option<String>,
    pub personality: Option<String>,
    pub expressions: Option<String>,
    pub secrets: Option<String>,
}

/// Flattens a secrets part, a plain mapping nested by path, to dotted paths; empty values are unset and skipped.
fn flatten_secrets(
    node: &Value,
    plan: &mut ImportPlan,
    issues: &mut Vec<StoreIssue>,
    prefix: &str,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(map) = node.as_object() else {
        if !node.is_null() {
            issues.push(issue(
                if prefix.is_empty() {
                    "(secrets)"
                } else {
                    prefix
                },
                "must be a mapping",
            ));
        }
        return out;
    };
    for (k, v) in map {
        let path = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        if v.is_object() {
            out.extend(flatten_secrets(v, plan, issues, &path));
            continue;
        }
        if v.is_null() || v == "" {
            continue;
        }
        if secret_path_of(&path).is_none() {
            plan.notes
                .push(format!("{path}: not a credential path, not imported"));
            continue;
        }
        match v.as_str() {
            Some(s) => {
                out.insert(path, s.to_string());
            }
            None => issues.push(issue(&path, "must be text")),
        }
    }
    out
}

/// Reads parts (STORE-IO-004): the settings as a mapping shaped like an export's `settings`, the personality as text, the expressions
/// as YAML and the secrets as a plain mapping nested by secret path. Only the parts given are replaced. A part whose text holds an
/// unpaired UTF-16 surrogate is an issue at the part's name, and nothing is planned from it (STORE-IO-007).
// @spec STORE-IO-004, STORE-IO-007
pub fn read_parts(parts: &ImportParts) -> (ImportPlan, Vec<StoreIssue>) {
    let mut plan = ImportPlan::default();
    let mut issues = Vec::new();
    // The part's text, or nothing with an issue at its name when the text holds an unpaired surrogate.
    let mut part = |name: &str, text: &Option<String>| -> Option<String> {
        let text = text.as_ref()?;
        match text_issue(name, text) {
            Some(i) => {
                issues.push(i);
                None
            }
            None => Some(text.clone()),
        }
    };
    let settings = part("settings", &parts.settings);
    let personality = part("personality", &parts.personality);
    let expressions = part("expressions", &parts.expressions);
    let secrets = part("secrets", &parts.secrets);
    if let Some(t) = &settings {
        match yaml_of(t, "settings") {
            Ok(v) => settings_part(
                &if v.is_null() { json!({}) } else { v },
                &mut plan,
                &mut issues,
            ),
            Err(i) => issues.push(i),
        }
    }
    if let Some(p) = personality {
        plan.personality = Some(Some(p));
    }
    if let Some(t) = &expressions {
        match yaml_of(t, "expressions") {
            Ok(v) => plan.expressions = Some(if v.is_null() { json!({}) } else { v }),
            Err(i) => issues.push(i),
        }
    }
    if let Some(t) = &secrets {
        match yaml_of(t, "secrets") {
            Ok(v) => plan.secrets = Some(flatten_secrets(&v, &mut plan, &mut issues, "")),
            Err(i) => issues.push(i),
        }
    }
    (plan, issues)
}

/// Why an export's key derivation parameters cannot be used, or `None`: integers, `N` a power of two from 2^10 to 2^20, `r` 1 to 16, `p`
/// 1 to 4, scrypt's memory (128·r·(N + 2) + 128·r·p bytes) within the 256 MiB an export may take, and a salt of at least 16 bytes.
fn kdf_problem(kdf: &Doc) -> Option<String> {
    let int = |k: &str| kdf.get(k).and_then(Value::as_i64);
    let (Some(n), Some(r), Some(p)) = (int("N"), int("r"), int("p")) else {
        return Some("N, r and p must be integers".into());
    };
    if !(1024..=1 << 20).contains(&n) || n & (n - 1) != 0 {
        return Some("N must be a power of two from 1024 to 1048576".into());
    }
    if !(1..=16).contains(&r) || !(1..=4).contains(&p) {
        return Some("r must be 1 to 16 and p 1 to 4".into());
    }
    if 128 * r * (n + 2) + 128 * r * p > EXPORT_MAXMEM as i64 {
        return Some(format!(
            "N, r and p ask for more than {EXPORT_MAXMEM} bytes of memory"
        ));
    }
    let salt_ok = kdf.get("salt").and_then(Value::as_str).is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && URL_SAFE_NO_PAD.decode(s).is_ok_and(|d| d.len() >= 16)
    });
    (!salt_ok).then(|| "the salt must be at least 16 bytes in base64url".into())
}

/// Opens an export's sealed credentials with the passphrase; a value that does not open is an issue naming its path.
pub fn open_secrets(
    sealed: &ExportSecrets,
    passphrase: &str,
) -> (BTreeMap<String, String>, Vec<StoreIssue>) {
    if let Some(problem) = kdf_problem(&sealed.kdf) {
        return (BTreeMap::new(), vec![issue("secrets.kdf", problem)]);
    }
    let salt = sealed
        .kdf
        .get("salt")
        .and_then(Value::as_str)
        .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
        .unwrap_or_default();
    let int = |k: &str| sealed.kdf.get(k).and_then(Value::as_i64).unwrap_or(0);
    let key = match derive_key(
        passphrase,
        &salt,
        int("N") as u64,
        int("r") as u32,
        int("p") as u32,
    ) {
        Ok(k) => k,
        Err(e) => {
            return (
                BTreeMap::new(),
                vec![issue(
                    "secrets.kdf",
                    format!("the key cannot be derived: {}", e.message),
                )],
            );
        }
    };
    let mut values = BTreeMap::new();
    let mut issues = Vec::new();
    for (path, text) in &sealed.values {
        let parsed = text
            .as_str()
            .and_then(|t| t.strip_prefix("enc1:"))
            .and_then(|t| t.split_once('.'))
            .and_then(|(n, b)| {
                let ok = |s: &str| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                };
                (ok(n) && ok(b)).then(|| {
                    (
                        URL_SAFE_NO_PAD.decode(n).ok(),
                        URL_SAFE_NO_PAD.decode(b).ok(),
                    )
                })
            });
        let Some((nonce, body)) = parsed else {
            issues.push(issue(path, "is not an enc1: value"));
            continue;
        };
        let opened = nonce.zip(body).and_then(|(nonce, body)| {
            let n: [u8; 12] = nonce.try_into().ok()?;
            let split = body.len().checked_sub(16)?;
            let tag: [u8; 16] = body[split..].try_into().ok()?;
            open_sealed(
                &key,
                path.as_bytes(),
                &Sealed {
                    nonce: n,
                    tag,
                    ciphertext: body[..split].to_vec(),
                },
            )
        });
        match opened {
            Some(plain) => {
                values.insert(path.clone(), String::from_utf8_lossy(&plain).into_owned());
            }
            None => issues.push(issue(
                path,
                "does not decrypt: a wrong passphrase, or the value was changed",
            )),
        }
    }
    (values, issues)
}

/// What an import would change: sections and documents added, changed or removed, and the credential paths set or removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub secrets_set: Vec<String>,
    pub secrets_removed: Vec<String>,
}

/// The change a plan makes to `store`, and a summary of it, paths only.
pub fn plan_change(
    store: &Store,
    plan: &ImportPlan,
) -> Result<(StoreChange, ImportSummary), StoreError> {
    let mut summary = ImportSummary::default();
    let mut change = StoreChange::default();
    let mut diff = |name: &str, before: Option<String>, after: Option<String>| match (before, after)
    {
        (None, Some(_)) => summary.added.push(name.into()),
        (Some(_), None) => summary.removed.push(name.into()),
        (Some(b), Some(a)) if b != a => summary.changed.push(name.into()),
        _ => {}
    };
    if let Some(sections) = &plan.sections {
        let current = store.sections()?;
        let mut names: Vec<&String> = current.keys().chain(sections.keys()).collect();
        names.sort();
        names.dedup();
        for p in names {
            diff(
                p,
                current.get(p).map(Value::to_string),
                sections.get(p).map(Value::to_string),
            );
        }
        change.sections = Some(sections.clone());
        change.replace_sections = true;
    }
    if let Some(p) = &plan.personality {
        diff("personality", store.personality()?, p.clone());
        change.personality = Some(p.clone());
    }
    if let Some(e) = &plan.expressions {
        let after = (!e.is_null()).then(|| e.to_string());
        diff(
            "expressions",
            store.expressions_raw()?.map(|v| v.to_string()),
            after,
        );
        change.expressions = Some((!e.is_null()).then(|| e.clone()));
    }
    if let Some(secrets) = &plan.secrets {
        summary.secrets_set = secrets.keys().cloned().collect();
        summary.secrets_removed = store
            .secret_paths()?
            .into_iter()
            .filter(|p| !secrets.contains_key(p))
            .collect();
        change.secrets = Some(
            secrets
                .iter()
                .map(|(k, v)| (k.clone(), Some(v.clone())))
                .collect(),
        );
        change.replace_secrets = true;
    }
    Ok((change, summary))
}

/// Imports a plan (STORE-IO-003): validated as a write is; with `dry_run` nothing is written; otherwise a backup is taken and the plan
/// applied in one write, so the revision becomes the previous one plus one (STORE-DB-011). A plan whose credentials are still sealed
/// must have been opened first.
// @spec STORE-IO-003, STORE-DB-011
pub fn import_plan(
    store: &mut Store,
    plan: &ImportPlan,
    dry_run: bool,
) -> Result<(WriteResult, ImportSummary), StoreError> {
    if plan.sealed.is_some() && plan.secrets.is_none() {
        return Err(StoreError::new(
            "usage",
            "the export's credentials are sealed: open them with the passphrase first",
        ));
    }
    let (change, summary) = plan_change(store, plan)?;
    let dry = WriteOptions {
        dry_run: true,
        ..WriteOptions::default()
    };
    let check = store.write(&change, &dry)?;
    if dry_run || !matches!(check, WriteResult::Committed { .. }) {
        return Ok((check, summary));
    }
    store.backup(None)?;
    Ok((store.write(&change, &WriteOptions::default())?, summary))
}

/// The outcome of importing into the store a program opens.
#[derive(Debug)]
pub struct ImportOutcome {
    pub result: WriteResult,
    pub summary: ImportSummary,
    /// Where a damaged store was moved, and why it was, when it was.
    pub moved: Option<std::path::PathBuf>,
    pub damaged: Option<String>,
}

/// Imports a plan into the store at `opts` (STORE-IO-003, STORE-TASK-006), as `config:import` and the dashboard's recovery import do: a
/// damaged store is never written, but moved aside for a new, unseeded store that takes the import; a dry run never moves anything.
// @spec STORE-IO-003, STORE-TASK-006
pub fn import_to_store(
    plan: &ImportPlan,
    mut opts: StoreOptions,
    dry_run: bool,
) -> Result<ImportOutcome, StoreError> {
    let (mut store, moved, damaged) = match Store::open(&opts) {
        Ok(s) => (s, None, None),
        Err(e) if e.kind == "damaged" && !dry_run => {
            let moved = move_damaged_aside(&opts.data_dir)?;
            opts.seed = false;
            (Store::open(&opts)?, Some(moved), Some(e.message))
        }
        Err(e) => return Err(e),
    };
    let (result, summary) = import_plan(&mut store, plan, dry_run)?;
    Ok(ImportOutcome {
        result,
        summary,
        moved,
        damaged,
    })
}

/// A plan prints what it replaces, never a credential's value or a sealed one (STORE-SET-007).
impl std::fmt::Debug for ImportPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportPlan")
            .field(
                "sections",
                &self.sections.as_ref().map(|s| s.keys().collect::<Vec<_>>()),
            )
            .field(
                "personality",
                &self.personality.as_ref().map(|p| p.as_ref().map(|_| "…")),
            )
            .field("expressions", &self.expressions.as_ref().map(|_| "…"))
            .field(
                "secrets",
                &self.secrets.as_ref().map(|s| s.keys().collect::<Vec<_>>()),
            )
            .field(
                "sealed",
                &self
                    .sealed
                    .as_ref()
                    .map(|s| s.values.keys().collect::<Vec<_>>()),
            )
            .field("notes", &self.notes)
            .finish()
    }
}

impl ImportPlan {
    /// The plan as the JSON the facade holds: an absent part is an absent key; a removed personality is `null`.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(s) = &self.sections {
            m.insert("sections".into(), Value::Object(s.clone()));
        }
        if let Some(p) = &self.personality {
            m.insert(
                "personality".into(),
                p.clone().map_or(Value::Null, Value::String),
            );
        }
        if let Some(e) = &self.expressions {
            m.insert("expressions".into(), e.clone());
        }
        if let Some(s) = &self.secrets {
            m.insert("secrets".into(), json!(s));
        }
        if let Some(s) = &self.sealed {
            m.insert("sealed".into(), json!({"kdf": s.kdf, "values": s.values}));
        }
        m.insert("notes".into(), json!(self.notes));
        Value::Object(m)
    }

    pub fn from_json(v: &Value) -> Result<ImportPlan, StoreError> {
        let bad = |what: &str| {
            StoreError::new(
                "usage",
                format!("the import plan's {what} is not of the plan's form"),
            )
        };
        let mut plan = ImportPlan::default();
        if let Some(s) = v.get("sections") {
            plan.sections = Some(s.as_object().ok_or_else(|| bad("sections"))?.clone());
        }
        match v.get("personality") {
            None => {}
            Some(Value::Null) => plan.personality = Some(None),
            Some(Value::String(s)) => plan.personality = Some(Some(s.clone())),
            Some(_) => return Err(bad("personality")),
        }
        if let Some(e) = v.get("expressions") {
            plan.expressions = Some(e.clone());
        }
        if let Some(s) = v.get("secrets") {
            let map = s.as_object().ok_or_else(|| bad("secrets"))?;
            let mut out = BTreeMap::new();
            for (k, val) in map {
                out.insert(
                    k.clone(),
                    val.as_str().ok_or_else(|| bad("secrets"))?.to_string(),
                );
            }
            plan.secrets = Some(out);
        }
        if let Some(s) = v.get("sealed") {
            let kdf = s
                .get("kdf")
                .and_then(Value::as_object)
                .ok_or_else(|| bad("sealed"))?;
            let values = s
                .get("values")
                .and_then(Value::as_object)
                .ok_or_else(|| bad("sealed"))?;
            plan.sealed = Some(ExportSecrets {
                kdf: kdf.clone(),
                values: values.clone(),
            });
        }
        plan.notes = v
            .get("notes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|n| n.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        Ok(plan)
    }
}

impl ImportSummary {
    pub fn to_json(&self) -> Value {
        json!({"added": self.added, "changed": self.changed, "removed": self.removed, "secretsSet": self.secrets_set, "secretsRemoved": self.secrets_removed})
    }
}
