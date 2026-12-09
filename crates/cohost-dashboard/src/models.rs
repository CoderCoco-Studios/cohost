//! The avatar model store, as `services/dashboard/src/models.ts` keeps it: the folder `<data dir>/dashboard/avatar-models`, the grammar of
//! a stored name, the name an upload derives, the judge of a glTF binary's head and the metadata it reads, the listing with its cache,
//! the temporary file of an upload and its commit (DASH-AV-MDL-001 to -003, -011 to -014, -018, -020, -022, -024 to -026, -028, -031).
//!
//! A request never builds a path from a name: the grammar decides which directory entries are models, and a name is matched against the
//! listing. A path the store writes is built inside the store from a `ModelName`, a name that has passed the grammar or was derived
//! (DSRV-RTE-087). Texts are `Text` values (UTF-16 code units where JavaScript would hold a lone surrogate) so that a refusal and a metadata
//! string are the Node server's, byte for byte (DSRV-RTE-079, -081, -082).
use crate::config::Loadable;
use crate::events::{Json, Text, number_text};
use crate::routes::{Fail, blocking, errno_text};
use crate::settings::{obj, s};
use bytes::Bytes;
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

/// Stored models per folder (DASH-AV-MDL-020).
pub const MODEL_MAX_COUNT: usize = 20;
/// Stored bytes per folder, all models together (DASH-AV-MDL-020).
pub const MODEL_MAX_TOTAL_BYTES: u64 = 2_147_483_648;
/// The longest stored file name, `.vrm` included (CFG-SCH-098).
pub const MODEL_NAME_MAX: usize = 80;
/// The largest JSON chunk the head check reads (DASH-AV-MDL-012, DASH-AV-MDL-024).
pub const JSON_CHUNK_MAX: u32 = 16 * 1024 * 1024;
/// The metadata strings are cut at this many code points (DASH-AV-MDL-013).
const TEXT_MAX: usize = 500;
/// The most expression names a model may list (DASH-AV-MDL-013).
const EXPRESSIONS_MAX: usize = 256;
/// The longest stem a derived name keeps: 76 characters and `.vrm` make the 80 of the grammar.
const MODEL_STEM_MAX: usize = MODEL_NAME_MAX - 4;
const INCOMING: &str = ".incoming-";
const JSON_CHUNK_TYPE: u32 = 0x4e4f_534a;

/// The extensions a stored model may require (DASH-AV-MDL-026).
pub const SUPPORTED_EXTENSIONS: [&str; 11] = [
    "VRM",
    "VRMC_vrm",
    "VRMC_springBone",
    "VRMC_node_constraint",
    "VRMC_materials_mtoon",
    "VRMC_materials_hdr_emissiveMultiplier",
    "KHR_materials_unlit",
    "KHR_materials_emissive_strength",
    "KHR_texture_transform",
    "KHR_mesh_quantization",
    "EXT_texture_webp",
];
/// Compression the renderer bundles no decoder for (DASH-AV-MDL-025).
const UNDECODABLE: [&str; 3] = [
    "KHR_draco_mesh_compression",
    "KHR_texture_basisu",
    "EXT_meshopt_compression",
];

/// VRM 0.x preset names to their VRM 1.0 expression names (DASH-AV-AVP-009).
const PRESET_0X: [(&str, &str); 17] = [
    ("neutral", "neutral"),
    ("a", "aa"),
    ("i", "ih"),
    ("u", "ou"),
    ("e", "ee"),
    ("o", "oh"),
    ("joy", "happy"),
    ("angry", "angry"),
    ("sorrow", "sad"),
    ("fun", "relaxed"),
    ("blink", "blink"),
    ("blink_l", "blinkLeft"),
    ("blink_r", "blinkRight"),
    ("lookup", "lookUp"),
    ("lookdown", "lookDown"),
    ("lookleft", "lookLeft"),
    ("lookright", "lookRight"),
];

/// The permission fields of VRM 1.0 and the usage label each shows under (DASH-AV-MDL-013).
const USAGE_1X: [(&str, &str); 9] = [
    ("avatarPermission", "Allowed users"),
    ("commercialUsage", "Commercial use"),
    ("creditNotation", "Credit"),
    ("modification", "Modification"),
    ("redistribution", "Redistribution"),
    ("allowExcessivelyViolentUsage", "Violent use"),
    ("allowExcessivelySexualUsage", "Sexual use"),
    (
        "allowPoliticalOrReligiousUsage",
        "Political or religious use",
    ),
    ("allowAntisocialOrHateUsage", "Antisocial or hateful use"),
];
/// The permission fields of VRM 0.x and their labels.
const USAGE_0X: [(&str, &str); 4] = [
    ("allowedUserName", "Allowed users"),
    ("commercialUssageName", "Commercial use"),
    ("violentUssageName", "Violent use"),
    ("sexualUssageName", "Sexual use"),
];

/// What the folder holds and what an upload may carry: `dashboard.models.max_bytes` from the loaded settings, the two fixed limits of
/// DASH-AV-MDL-020 and the idle limit of DASH-AV-MDL-023.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelLimits {
    pub max_bytes: u64,
    pub max_models: usize,
    pub max_total_bytes: u64,
    /// How long an upload may go without a byte before it is aborted with 408 (DASH-AV-MDL-023): 30 s, a value a test makes small.
    pub idle: Duration,
}

impl Default for ModelLimits {
    /// The default of CFG-SCH-100: 100 MiB for one upload.
    fn default() -> Self {
        ModelLimits {
            max_bytes: 104_857_600,
            max_models: MODEL_MAX_COUNT,
            max_total_bytes: MODEL_MAX_TOTAL_BYTES,
            idle: Duration::from_secs(30),
        }
    }
}

impl ModelLimits {
    /// The limits of the loaded config's `dashboard.models.max_bytes`, a whole number as the config's integer rule takes it.
    pub fn from_config(cfg: &Value) -> Result<ModelLimits, String> {
        const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
        let key = &cfg["dashboard"]["models"]["max_bytes"];
        let max_bytes = key
            .as_f64()
            .filter(|x| x.fract() == 0.0 && *x > 0.0 && *x <= MAX_SAFE)
            .map(|x| x as u64)
            .ok_or_else(|| "dashboard.models.max_bytes is not a positive integer".to_string())?;
        Ok(ModelLimits {
            max_bytes,
            ..ModelLimits::default()
        })
    }
}

// ------------------------------------------------------------------------------------------------------------------ names

/// The folder the models live in: `<data dir>/dashboard/avatar-models`. The data directory is the caller's, never looked up here
/// (DASH-AV-MDL-001, DSRV-RTE-077).
pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("dashboard").join("avatar-models")
}

/// The grammar of a stored file name (DASH-AV-MDL-002): `^[A-Za-z0-9][A-Za-z0-9 _.-]*\.vrm$` and at most 80 characters.
// @spec DASH-AV-MDL-002
pub fn model_name_ok(name: &str) -> bool {
    let b = name.as_bytes();
    // Every character is ASCII, so the length in UTF-16 code units is the length in bytes.
    name.is_ascii()
        && (5..=MODEL_NAME_MAX).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && name.ends_with(".vrm")
        && b[1..b.len() - 4]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b' ' | b'_' | b'.' | b'-'))
}

/// A stored model's file name that is in the grammar (DASH-AV-MDL-002): made by `new`, which checks it, or by `derive`, whose result is in
/// the grammar by construction. The store builds every path it writes from one and from its own folder, so no method takes a path or an
/// unchecked name from outside (DSRV-RTE-087).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelName(String);

impl ModelName {
    /// The name, when it is in the grammar.
    // @spec DSRV-RTE-087
    pub fn new(name: &str) -> Option<ModelName> {
        model_name_ok(name).then(|| ModelName(name.to_string()))
    }

    /// The stored name an upload's `name` query derives (DASH-AV-MDL-018).
    // @spec DSRV-RTE-087
    pub fn derive(query: &str) -> ModelName {
        let name = derived_name(query);
        debug_assert!(model_name_ok(&name), "a derived name is in the grammar");
        ModelName(name)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Two names that differ only in case are one name (DASH-AV-MDL-003): `a.toLowerCase() === b.toLowerCase()`.
// @spec DASH-AV-MDL-003
pub fn same_model(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The stored name an upload's `name` query derives (DASH-AV-MDL-018), as `derivedName` does; the crate's result equals Node's for every
/// name of the golden corpus (DSRV-RTE-081).
// @spec DASH-AV-MDL-018, DSRV-RTE-081
pub fn derived_name(query: &str) -> String {
    let last = query.rsplit(['/', '\\']).next().unwrap_or("");
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(last);
    let bare = match nfc.len().checked_sub(4) {
        Some(at) if nfc.as_bytes()[at..].eq_ignore_ascii_case(b".vrm") => &nfc[..at],
        _ => &nfc,
    };
    let mut stem = String::new();
    for c in bare.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '.' | '-') {
            stem.push(c);
        } else {
            (0..c.len_utf16()).for_each(|_| stem.push('_'));
        }
    }
    let stem: String = stem
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .chars()
        .take(MODEL_STEM_MAX)
        .collect();
    format!("{}.vrm", if stem.is_empty() { "model" } else { &stem })
}

// ------------------------------------------------------------------------------------------------------------------ the head

/// A model's metadata, normalised from the VRM 1.0 or 0.x `meta` (DASH-AV-MDL-011 to -013).
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    /// `"1"` or `"0"`.
    pub vrm: &'static str,
    pub title: Text,
    pub authors: Vec<Text>,
    pub license_name: Option<Text>,
    pub license_url: Option<Text>,
    pub usage: Vec<(&'static str, Text)>,
    pub expressions: Vec<Text>,
}

fn opt(t: &Option<Text>) -> Json {
    t.as_ref().map_or(Json::Null, |t| Json::Str(t.clone()))
}

impl Meta {
    /// The metadata as the Node store lists it: `{vrm, title, authors, license: {name, url}, usage: [{label, value}], expressions}`.
    pub fn to_json(&self) -> Json {
        let usage = self
            .usage
            .iter()
            .map(|(label, value)| {
                obj(vec![
                    ("label", s(label)),
                    ("value", Json::Str(value.clone())),
                ])
            })
            .collect();
        obj(vec![
            ("vrm", s(self.vrm)),
            ("title", Json::Str(self.title.clone())),
            (
                "authors",
                Json::Arr(self.authors.iter().map(|a| Json::Str(a.clone())).collect()),
            ),
            (
                "license",
                obj(vec![
                    ("name", opt(&self.license_name)),
                    ("url", opt(&self.license_url)),
                ]),
            ),
            ("usage", Json::Arr(usage)),
            (
                "expressions",
                Json::Arr(
                    self.expressions
                        .iter()
                        .map(|e| Json::Str(e.clone()))
                        .collect(),
                ),
            ),
        ])
    }
}

/// What `judge_head` decides about the bytes it has: more are needed, the head fails, or it passes.
#[derive(Debug, Clone, PartialEq)]
pub enum HeadVerdict {
    /// The verdict must see this many bytes before it can decide.
    Need(usize),
    Error(Text),
    /// `judgeHead` throws where it converts an `extensionsRequired` entry to text and `String(entry)` throws (DSRV-RTE-082): there is no
    /// verdict, and a listing gives the file the error of a file that cannot be read. The text is what `Object.prototype.toString.call`
    /// gives the entry that threw (`[object Object]` or `[object Array]`), which an upload's refusal names (DSRV-RTE-106).
    Throws(&'static str),
    Ok {
        total: u32,
        meta: Meta,
    },
}

impl HeadVerdict {
    /// `{need}`, `{error}`, `{throws: true}` or `{ok: true, total, meta}`, as the golden corpus records the Node judge's verdict.
    pub fn to_json(&self) -> Json {
        match self {
            HeadVerdict::Need(n) => obj(vec![("need", Json::Num(*n as f64))]),
            HeadVerdict::Error(e) => obj(vec![("error", Json::Str(e.clone()))]),
            HeadVerdict::Throws(_) => obj(vec![("throws", Json::Bool(true))]),
            HeadVerdict::Ok { total, meta } => obj(vec![
                ("ok", Json::Bool(true)),
                ("total", Json::Num(f64::from(*total))),
                ("meta", meta.to_json()),
            ]),
        }
    }
}

fn fail(message: &str) -> HeadVerdict {
    HeadVerdict::Error(Text::from(message))
}

fn units(t: &Text) -> Vec<u16> {
    match t {
        Text::Utf8(x) => x.encode_utf16().collect(),
        Text::Wide(u) => u.clone(),
    }
}

/// `String(value)` for a parsed JSON value (DSRV-RTE-082), `None` where it throws: an object is `[object Object]` unless it has an own
/// member named `toString` (JSON never holds a function, so the conversion finds no callable `toString`, and the inherited `valueOf`
/// answers the object itself, which is no primitive: a TypeError, whatever the member holds); an array its members' texts joined by `,`
/// with `null` as the empty text, throwing where a member does; a number as `Number::toString` writes it.
fn js_string(v: &Json) -> Option<Vec<u16>> {
    let plain = |x: &str| Some(x.encode_utf16().collect::<Vec<u16>>());
    match v {
        Json::Null => plain("null"),
        Json::Bool(b) => plain(if *b { "true" } else { "false" }),
        Json::Num(n) => plain(&number_text(*n).unwrap_or_else(|| {
            if n.is_nan() {
                "NaN".into()
            } else if *n > 0.0 {
                "Infinity".into()
            } else {
                "-Infinity".into()
            }
        })),
        Json::Str(t) => Some(units(t)),
        Json::Obj(members) => {
            if members.iter().any(|(key, _)| key.is("toString")) {
                None
            } else {
                plain("[object Object]")
            }
        }
        Json::Arr(items) => {
            let mut out = Vec::new();
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(u16::from(b','));
                }
                if !matches!(item, Json::Null) {
                    out.extend(js_string(item)?);
                }
            }
            Some(out)
        }
    }
}

fn is_obj(v: Option<&Json>) -> bool {
    matches!(v, Some(Json::Obj(_)))
}

/// The first 500 code points of a text, a lone surrogate counting as one (DASH-AV-MDL-013).
fn cut(t: &Text) -> Text {
    match t {
        Text::Utf8(x) => {
            if x.chars().nth(TEXT_MAX).is_none() {
                t.clone()
            } else {
                Text::Utf8(x.chars().take(TEXT_MAX).collect())
            }
        }
        Text::Wide(u) => {
            let (mut i, mut n) = (0, 0);
            while i < u.len() && n < TEXT_MAX {
                let pair = (0xd800..0xdc00).contains(&u[i])
                    && u.get(i + 1).is_some_and(|l| (0xdc00..0xe000).contains(l));
                i += if pair { 2 } else { 1 };
                n += 1;
            }
            Text::from_units(u[..i].to_vec())
        }
    }
}

fn text(v: Option<&Json>) -> Option<Text> {
    match v {
        Some(Json::Str(t)) => Some(cut(t)),
        _ => None,
    }
}

fn starts_with(t: &Text, prefix: &str) -> bool {
    units(t).starts_with(&prefix.encode_utf16().collect::<Vec<u16>>())
}

/// The metadata of a judged head, normalised from the VRM 1.0 or 0.x `meta` (DASH-AV-MDL-011 to -013).
fn describe(json: &Json, v1: bool) -> Meta {
    let exts = json.get("extensions");
    let ext = exts.and_then(|e| e.get(if v1 { "VRMC_vrm" } else { "VRM" }));
    let ext = if is_obj(ext) { ext } else { None };
    let meta = ext.and_then(|e| e.get("meta"));
    let meta = if is_obj(meta) { meta } else { None };
    let mut usage = Vec::new();
    for (field, label) in if v1 { &USAGE_1X[..] } else { &USAGE_0X[..] } {
        match meta.and_then(|m| m.get(field)) {
            Some(Json::Bool(b)) => usage.push((
                *label,
                Text::from(if *b { "Allowed" } else { "Not allowed" }),
            )),
            Some(Json::Str(t)) => usage.push((*label, cut(t))),
            _ => {}
        }
    }
    let field = |k: &str| meta.and_then(|m| m.get(k));
    if v1 {
        let ex = ext.and_then(|e| e.get("expressions"));
        let keys = |k: &str| -> Vec<Text> {
            match ex.and_then(|e| e.get(k)) {
                Some(Json::Obj(m)) => m.iter().map(|(name, _)| name.clone()).collect(),
                _ => Vec::new(),
            }
        };
        let names = [keys("preset"), keys("custom")].concat();
        let authors = match field("authors") {
            Some(Json::Arr(list)) => list
                .iter()
                .filter_map(|a| {
                    if let Json::Str(t) = a {
                        Some(cut(t))
                    } else {
                        None
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        return Meta {
            vrm: "1",
            title: text(field("name")).unwrap_or_else(|| Text::from("")),
            authors,
            license_name: None,
            license_url: text(field("licenseUrl")),
            usage,
            expressions: unique(names),
        };
    }
    let master = ext.and_then(|e| e.get("blendShapeMaster"));
    let groups: &[Json] = match master.and_then(|m| m.get("blendShapeGroups")) {
        Some(Json::Arr(list)) if is_obj(master) => list,
        _ => &[],
    };
    let mut names = Vec::new();
    for g in groups {
        let Some(Json::Str(name)) = g.get("name") else {
            continue;
        };
        let preset = match g.get("presetName") {
            Some(Json::Str(p)) => p
                .as_str()
                .and_then(|p| PRESET_0X.iter().find(|(from, _)| *from == p))
                .map(|(_, to)| Text::from(*to)),
            _ => None,
        };
        names.push(preset.unwrap_or_else(|| cut(name)));
    }
    let author = text(field("author")).filter(|a| !a.is_empty());
    Meta {
        vrm: "0",
        title: text(field("title")).unwrap_or_else(|| Text::from("")),
        authors: author.into_iter().collect(),
        license_name: text(field("licenseName")),
        license_url: text(field("otherLicenseUrl")),
        usage,
        expressions: unique(names),
    }
}

/// The code units of a text, without copying it.
enum Units<'a> {
    Narrow(std::str::EncodeUtf16<'a>),
    Wide(std::iter::Copied<std::slice::Iter<'a, u16>>),
}

impl Iterator for Units<'_> {
    type Item = u16;
    fn next(&mut self) -> Option<u16> {
        match self {
            Units::Narrow(i) => i.next(),
            Units::Wide(i) => i.next(),
        }
    }
}

fn code_units(t: &Text) -> Units<'_> {
    match t {
        Text::Utf8(x) => Units::Narrow(x.encode_utf16()),
        Text::Wide(u) => Units::Wide(u.iter().copied()),
    }
}

/// Expression names are sorted by UTF-16 code unit, de-duplicated and capped at 256 (DASH-AV-MDL-013). The sort compares the code units
/// of two names in place and the duplicates are the neighbours it leaves, so a chunk of many names costs no copy of them and no set.
fn unique(mut names: Vec<Text>) -> Vec<Text> {
    let by_units = |a: &Text, b: &Text| -> Ordering { code_units(a).cmp(code_units(b)) };
    names.sort_by(by_units);
    names.dedup_by(|a, b| by_units(a, b) == Ordering::Equal);
    names.truncate(EXPRESSIONS_MAX);
    names
}

/// Judges the glTF binary head held in `buf`, as far as it reaches (DASH-AV-MDL-024 to -026): the magic, version 2, the first chunk the
/// JSON chunk within 16 MiB, parseable JSON naming a VRM extension with its object present, no required or undecodable extension outside
/// the supported list, and no buffer or image that refers to a file. `Need` is how many bytes the verdict must see before it can decide.
/// The chunk is read as lossy UTF-8 and by the crate's JavaScript JSON reader; one nested deeper than 512 levels does not parse
/// (DSRV-RTE-078).
// @spec DASH-AV-MDL-012, DASH-AV-MDL-024, DASH-AV-MDL-025, DASH-AV-MDL-026, DSRV-RTE-078, DSRV-RTE-082
pub fn judge_head(buf: &[u8]) -> HeadVerdict {
    let word = |at: usize| u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]);
    if buf.len() < 4 {
        return HeadVerdict::Need(12);
    }
    if &buf[..4] != b"glTF" {
        return fail("not a glTF binary: the magic is not glTF");
    }
    if buf.len() < 8 {
        return HeadVerdict::Need(12);
    }
    if word(4) != 2 {
        return fail("the glTF version is not 2");
    }
    if buf.len() < 12 {
        return HeadVerdict::Need(12);
    }
    let total = word(8);
    if buf.len() < 20 {
        return HeadVerdict::Need(20);
    }
    if word(16) != JSON_CHUNK_TYPE {
        return fail("the first chunk is not the JSON chunk");
    }
    let len = word(12);
    if len > JSON_CHUNK_MAX {
        return fail("the JSON chunk is over 16 MiB");
    }
    let end = 20 + len as usize;
    if buf.len() < end {
        return HeadVerdict::Need(end);
    }
    let Some(parsed) = Json::parse(&String::from_utf8_lossy(&buf[20..end])) else {
        return fail("the JSON chunk does not parse");
    };
    if !matches!(parsed, Json::Obj(_)) {
        return fail("the JSON chunk is not an object");
    }
    let used: Vec<&Text> = match parsed.get("extensionsUsed") {
        Some(Json::Arr(list)) => list
            .iter()
            .filter_map(|e| if let Json::Str(t) = e { Some(t) } else { None })
            .collect(),
        _ => Vec::new(),
    };
    let exts = parsed.get("extensions");
    let has =
        |name: &str| used.iter().any(|t| t.is(name)) && is_obj(exts.and_then(|e| e.get(name)));
    let (v1, v0) = (has("VRMC_vrm"), has("VRM"));
    if !v1 && !v0 {
        return fail(
            "no VRMC_vrm or VRM extension is listed in extensionsUsed with its object present",
        );
    }
    if let Some(Json::Arr(required)) = parsed.get("extensionsRequired") {
        for e in required {
            if !matches!(e, Json::Str(t) if t.as_str().is_some_and(|n| SUPPORTED_EXTENSIONS.contains(&n)))
            {
                let Some(named) = js_string(e) else {
                    return HeadVerdict::Throws(if matches!(e, Json::Arr(_)) {
                        "[object Array]"
                    } else {
                        "[object Object]"
                    });
                };
                let mut message: Vec<u16> = "extensionsRequired names ".encode_utf16().collect();
                message.extend(named);
                message.extend(", which the renderer does not load".encode_utf16());
                return HeadVerdict::Error(Text::from_units(message));
            }
        }
    }
    for e in &used {
        if let Some(n) = e.as_str().filter(|n| UNDECODABLE.contains(n)) {
            return fail(&format!(
                "{n} is not loaded: the renderer bundles no decoder for it"
            ));
        }
    }
    for (key, what) in [("buffers", "buffer"), ("images", "image")] {
        let Some(Json::Arr(list)) = parsed.get(key) else {
            continue;
        };
        for item in list {
            if is_obj(Some(item))
                && let Some(uri) = item.get("uri")
                && !matches!(uri, Json::Str(t) if starts_with(t, "data:"))
            {
                return fail(&format!("a {what} refers to a file outside the model"));
            }
        }
    }
    HeadVerdict::Ok {
        total,
        meta: describe(&parsed, v1),
    }
}

// ------------------------------------------------------------------------------------------------------------------ the folder

/// A listed file's head: its metadata, or why it failed.
#[derive(Debug, Clone, PartialEq)]
pub enum Head {
    Meta(Meta),
    Error(Text),
}

/// A stored model as the store knows it: its file, and either its metadata or why its head failed.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Epoch milliseconds, rounded toward zero.
    pub modified: i64,
    /// `<size hex>-<modified ms hex>`: the etag of DASH-AV-MDL-004 without `W/"` and `"`.
    pub version: String,
    pub head: Head,
}

impl Stored {
    /// Why the head failed, when it did.
    pub fn error(&self) -> Option<&Text> {
        match &self.head {
            Head::Error(e) => Some(e),
            Head::Meta(_) => None,
        }
    }
}

/// The end of a commit: the file is in place, or the name was taken (DASH-AV-MDL-028).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commit {
    Ok,
    Exists,
}

struct Cached {
    size: u64,
    mtime_ms: i64,
    head: Head,
}

/// What a head judgement tells a probe a test has installed: a listing finds another judging and waits for it, or it begins to judge.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JudgeEvent {
    Waiting(String),
    Judging(String),
}

/// The name a probe is given for the judgement of an upload's head.
#[doc(hidden)]
pub const UPLOAD_PROBE_NAME: &str = "<upload>";

#[doc(hidden)]
pub type JudgeProbe = Arc<dyn Fn(JudgeEvent) + Send + Sync>;

/// A seam a test installs to fail the write of an upload's chunk: called before each write, it gives the error the write is to fail with.
#[doc(hidden)]
pub type WriteFault = Arc<dyn Fn() -> Option<io::Error> + Send + Sync>;

/// A seam a test installs to act just before a commit links the temporary file to its name, as a writer outside the process would.
#[doc(hidden)]
pub type LinkHook = Arc<dyn Fn() + Send + Sync>;

/// A temporary upload file the store created in its own folder; the only path `ModelStore::commit` takes besides a `ModelName`.
#[derive(Debug)]
pub struct Incoming {
    path: PathBuf,
}

impl Incoming {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// An upload's temporary file while its body arrives: the open handle and the `Incoming` the store made. Dropping it removes the file,
/// so an upload that is refused, fails, times out or whose client leaves (its future dropped) leaves nothing behind, and so does the end
/// of a commit, after which the temporary name is not needed (DASH-AV-MDL-028, DASH-AV-MDL-030, DSRV-RTE-101).
pub struct Pending {
    file: Arc<File>,
    incoming: Arc<Incoming>,
    at: u64,
}

impl Drop for Pending {
    fn drop(&mut self) {
        // After a rename the name is gone already; any other failure leaves the file for the next start's sweep.
        let _ = std::fs::remove_file(self.incoming.path());
    }
}

/// The one upload slot of a store, held while an upload runs and given back when this is dropped, however the upload ends
/// (DSRV-RTE-100).
pub struct UploadSlot(Arc<ModelStore>);

impl Drop for UploadSlot {
    fn drop(&mut self) {
        self.0.slot.store(false, AtomicOrdering::SeqCst);
    }
}

/// The stored-model folder: listing, the head checks and their cache, the temporary file of an upload, and the start-up sweep. The
/// methods that read or write the disk block; the `_async` forms run them on the runtime's blocking pool.
pub struct ModelStore {
    dir: PathBuf,
    cache: Mutex<HashMap<String, Cached>>,
    /// Held while one head is judged: a chunk may be 16 MiB of JSON, and the Node server parses one at a time (DSRV-RTE-085).
    judging: Mutex<()>,
    probe: Option<JudgeProbe>,
    fault: Option<WriteFault>,
    link_hook: Option<LinkHook>,
    /// Whether an upload holds the slot (DSRV-RTE-100).
    slot: AtomicBool,
}

pub(crate) fn hex(n: i64) -> String {
    if n < 0 {
        format!("-{:x}", n.unsigned_abs())
    } else {
        format!("{n:x}")
    }
}

/// A head that could not be read: only the error code leaves the store, since a message can carry the folder's absolute path.
fn unreadable(e: &io::Error) -> Head {
    cannot_read(
        e.raw_os_error()
            .and_then(errno_text)
            .map_or("unknown error", |(code, _)| code),
    )
}

fn cannot_read(code: &str) -> Head {
    Head::Error(Text::from(format!("the file cannot be read ({code})")))
}

fn ends_inside() -> Head {
    Head::Error(Text::from("the file ends inside its glTF head"))
}

/// The head of a regular file, read one step at a time (never more than its declared JSON chunk). Opened without following a link and
/// without blocking on a FIFO or device (DASH-AV-MDL-002).
fn judge_file(path: &Path, size: u64) -> Head {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => return unreadable(&e),
    };
    match file.metadata() {
        Ok(m) if !m.is_file() => return Head::Error(Text::from("the entry is not a regular file")),
        Ok(_) => {}
        Err(e) => return unreadable(&e),
    }
    let mut buf: Vec<u8> = Vec::new();
    loop {
        match judge_head(&buf) {
            HeadVerdict::Ok { meta, .. } => return Head::Meta(meta),
            HeadVerdict::Error(e) => return Head::Error(e),
            // Node's `judgeHead` threw a TypeError, which has no code (DSRV-RTE-082).
            HeadVerdict::Throws(_) => return cannot_read("unknown error"),
            HeadVerdict::Need(need) => {
                if need as u64 > size {
                    return ends_inside();
                }
                let mut next = vec![0u8; need - buf.len()];
                match file.read_at(&mut next, buf.len() as u64) {
                    Ok(n) if n < next.len() => return ends_inside(),
                    Ok(_) => buf.extend(next),
                    Err(e) => return unreadable(&e),
                }
            }
        }
    }
}

/// `a.toLowerCase()` then `a`, as the Node listing sorts: by name without regard to case, ties by the name itself.
fn by_name_ci(a: &Stored, b: &Stored) -> std::cmp::Ordering {
    a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then_with(|| a.name.cmp(&b.name))
}

impl ModelStore {
    pub fn new(dir: PathBuf) -> ModelStore {
        ModelStore {
            dir,
            cache: Mutex::new(HashMap::new()),
            judging: Mutex::new(()),
            probe: None,
            fault: None,
            link_hook: None,
            slot: AtomicBool::new(false),
        }
    }

    /// A store whose chunk writes fail with the error `fault` gives, while it gives one (a full disk, in a test).
    #[doc(hidden)]
    pub fn with_write_fault(mut self, fault: WriteFault) -> ModelStore {
        self.fault = Some(fault);
        self
    }

    /// A store that calls `hook` just before a commit links the temporary file to its name (DSRV-RTE-104).
    #[doc(hidden)]
    pub fn with_link_hook(mut self, hook: LinkHook) -> ModelStore {
        self.link_hook = Some(hook);
        self
    }

    /// A store that tells `probe` when a listing waits for another's judgement and when it begins one.
    #[doc(hidden)]
    pub fn with_probe(mut self, probe: JudgeProbe) -> ModelStore {
        self.probe = Some(probe);
        self
    }

    fn cached(&self, name: &str, size: u64, mtime_ms: i64) -> Option<Head> {
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .filter(|c| c.size == size && c.mtime_ms == mtime_ms)
            .map(|c| c.head.clone())
    }

    /// The head of a listed file: the cached one while its size and modification time stand, else the one judgement of it. Only one head is
    /// judged at a time in a store (the judgement parses a JSON chunk of up to 16 MiB), and a listing that waited takes the head the one
    /// before it cached when that is the file it wanted (DSRV-RTE-085).
    // @spec DSRV-RTE-085
    fn head_of(&self, name: &str, path: &Path, size: u64, mtime_ms: i64) -> Head {
        if let Some(head) = self.cached(name, size, mtime_ms) {
            return head;
        }
        let _one = match self.judging.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => {
                if let Some(probe) = &self.probe {
                    probe(JudgeEvent::Waiting(name.to_string()));
                }
                self.judging.lock().unwrap_or_else(|e| e.into_inner())
            }
        };
        if let Some(head) = self.cached(name, size, mtime_ms) {
            return head;
        }
        if let Some(probe) = &self.probe {
            probe(JudgeEvent::Judging(name.to_string()));
        }
        let head = judge_file(path, size);
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).insert(
            name.to_string(),
            Cached {
                size,
                mtime_ms,
                head: head.clone(),
            },
        );
        head
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Judges the head of an upload under the same lock as a listing's judgement, so that the JSON chunks of up to 16 MiB are never parsed
    /// at once (DSRV-RTE-085). A test's probe sees it as the file `<upload>`, a name no stored model can have. The lock is held only for
    /// the judgement, on the blocking pool, and never across an await.
    // @spec DSRV-RTE-085
    pub fn judge_upload(&self, buf: &[u8]) -> HeadVerdict {
        let _one = match self.judging.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => {
                if let Some(probe) = &self.probe {
                    probe(JudgeEvent::Waiting(UPLOAD_PROBE_NAME.to_string()));
                }
                self.judging.lock().unwrap_or_else(|e| e.into_inner())
            }
        };
        if let Some(probe) = &self.probe {
            probe(JudgeEvent::Judging(UPLOAD_PROBE_NAME.to_string()));
        }
        judge_head(buf)
    }

    /// `judge_upload` on the blocking pool; the buffer comes back with the verdict.
    pub async fn judge_upload_async(
        self: &Arc<Self>,
        buf: Vec<u8>,
    ) -> Result<(Vec<u8>, HeadVerdict), Fail> {
        let store = self.clone();
        blocking(move || {
            let v = store.judge_upload(&buf);
            (buf, v)
        })
        .await
    }

    /// The names in the folder that a `String` holds, empty when the folder does not exist yet.
    fn names(&self) -> Result<Vec<String>, Fail> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Fail::io(&e, "scandir", &self.dir)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| Fail::io(&e, "scandir", &self.dir))?;
            // A name that is not UTF-8 is not in the grammar, and Node's lossy name would not find its file again.
            if let Ok(name) = entry.file_name().into_string() {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// Removes every `.incoming-*` file left by an earlier run (DASH-AV-MDL-031). Creates nothing.
    // @spec DASH-AV-MDL-031
    pub fn sweep(&self) -> Result<(), Fail> {
        for name in self.names()? {
            if name.starts_with(INCOMING) {
                let _ = std::fs::remove_file(self.dir.join(name));
            }
        }
        Ok(())
    }

    /// The folder's entries that are regular files with a grammar name (DASH-AV-MDL-002), sorted, with their head checks
    /// (DASH-AV-MDL-011, DASH-AV-MDL-014).
    // @spec DASH-AV-MDL-002, DASH-AV-MDL-003, DASH-AV-MDL-011, DASH-AV-MDL-014
    pub fn stored(&self) -> Result<Vec<Stored>, Fail> {
        let mut out = Vec::new();
        for name in self.names()? {
            if !model_name_ok(&name) {
                continue;
            }
            let path = self.dir.join(&name);
            let Ok(md) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if !md.is_file() {
                continue; // a symbolic link or a directory is never listed (DASH-AV-MDL-002)
            }
            let bytes = md.len();
            let modified = ((i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec()))
                / 1_000_000) as i64;
            let version = format!("{:x}-{}", bytes, hex(modified));
            let head = self.head_of(&name, &path, bytes, modified);
            out.push(Stored {
                name,
                path,
                bytes,
                modified,
                version,
                head,
            });
        }
        out.sort_by(by_name_ci);
        Ok(out)
    }

    /// The stored models a selection may name: those listed without an error.
    pub fn loadable(&self) -> Result<Vec<Loadable>, Fail> {
        Ok(self
            .stored()?
            .into_iter()
            .filter(|m| m.error().is_none())
            .map(|m| Loadable {
                name: m.name,
                version: m.version,
            })
            .collect())
    }

    /// Unlinks the entry `name` of this store's own folder (DSRV-RTE-093).
    // @spec DSRV-RTE-093
    ///
    /// The path is built here from a `ModelName` and handed to `unlink` as it is: `unlink` never follows a link in the last component
    /// and never removes a directory (it fails `EISDIR`), so an entry that became a link or a directory since the listing is
    /// answered as Node's `unlink` answers it.
    pub fn remove(&self, name: &ModelName) -> io::Result<()> {
        std::fs::remove_file(self.dir.join(name.as_str()))
    }

    /// `sweep` on the blocking pool.
    pub async fn sweep_async(self: &Arc<Self>) -> Result<(), Fail> {
        let store = self.clone();
        blocking(move || store.sweep()).await?
    }

    /// `stored` on the blocking pool.
    pub async fn stored_async(self: &Arc<Self>) -> Result<Vec<Stored>, Fail> {
        let store = self.clone();
        blocking(move || store.stored()).await?
    }

    /// `loadable` on the blocking pool.
    pub async fn loadable_async(self: &Arc<Self>) -> Result<Vec<Loadable>, Fail> {
        let store = self.clone();
        blocking(move || store.loadable()).await?
    }

    /// Creates `.incoming-<16 hex>` exclusively in the folder, mode 0644, making the folder at the first upload (DASH-AV-MDL-001,
    /// DASH-AV-MDL-022).
    // @spec DASH-AV-MDL-001, DASH-AV-MDL-022
    pub fn create_temp(&self) -> io::Result<(File, Incoming)> {
        std::fs::create_dir_all(&self.dir)?;
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
        let path = self.dir.join(format!(
            "{INCOMING}{}",
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&path)?;
        Ok((file, Incoming { path }))
    }

    /// Takes the upload slot, or `None` when an upload holds it (DSRV-RTE-100).
    // @spec DSRV-RTE-100
    pub fn take_slot(self: &Arc<Self>) -> Option<UploadSlot> {
        self.slot
            .compare_exchange(false, true, AtomicOrdering::SeqCst, AtomicOrdering::SeqCst)
            .ok()
            .map(|_| UploadSlot(self.clone()))
    }

    /// `names` on the blocking pool.
    pub async fn names_async(self: &Arc<Self>) -> Result<Vec<String>, Fail> {
        let store = self.clone();
        blocking(move || store.names()).await?
    }

    /// Makes the temporary file of an upload on the blocking pool. The `Pending` is made there, so that a caller that was dropped while
    /// the file was being made still has it removed when the task ends (DSRV-RTE-101).
    // @spec DSRV-RTE-101
    pub async fn begin_async(self: &Arc<Self>) -> io::Result<Pending> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let (file, incoming) = store.create_temp()?;
            Ok(Pending {
                file: Arc::new(file),
                incoming: Arc::new(incoming),
                at: 0,
            })
        })
        .await
        .map_err(io::Error::other)?
    }

    /// Appends `chunk` to the upload's temporary file on the blocking pool and returns when it is written, so that the caller takes the
    /// next chunk from the request only after this one is on disk (DSRV-RTE-101).
    // @spec DSRV-RTE-101
    pub async fn write_async(self: &Arc<Self>, p: &mut Pending, chunk: Bytes) -> io::Result<()> {
        let (store, file, at) = (self.clone(), p.file.clone(), p.at);
        let len = chunk.len() as u64;
        tokio::task::spawn_blocking(move || {
            if let Some(fault) = &store.fault
                && let Some(e) = fault()
            {
                return Err(e);
            }
            file.write_all_at(&chunk, at)
        })
        .await
        .map_err(io::Error::other)??;
        p.at += len;
        Ok(())
    }

    /// `commit` of an upload's temporary file on the blocking pool.
    pub async fn commit_async(
        self: &Arc<Self>,
        p: &Pending,
        dest: ModelName,
        replace: bool,
    ) -> io::Result<Commit> {
        let (store, incoming) = (self.clone(), p.incoming.clone());
        tokio::task::spawn_blocking(move || store.commit(&incoming, &dest, replace))
            .await
            .map_err(io::Error::other)?
    }

    /// Links (without replace) or renames (with it) a finished temporary file to the stored name `dest` in this store's folder
    /// (DASH-AV-MDL-028). The destination is built here from the folder and a checked name (DSRV-RTE-087).
    // @spec DASH-AV-MDL-028, DSRV-RTE-087
    pub fn commit(&self, tmp: &Incoming, dest: &ModelName, replace: bool) -> io::Result<Commit> {
        let dest = self.dir.join(dest.as_str());
        if replace {
            std::fs::rename(&tmp.path, &dest)?;
            return Ok(Commit::Ok);
        }
        if let Some(hook) = &self.link_hook {
            hook();
        }
        match std::fs::hard_link(&tmp.path, &dest) {
            Ok(()) => Ok(Commit::Ok),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(Commit::Exists),
            Err(e) => Err(e),
        }
    }
}
