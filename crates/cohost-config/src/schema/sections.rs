//! The settings schema, key by key: the Rust definition of what `packages/config/src/schema.ts` states in zod (CORE-SCH-001).
//! Every section and key keeps the name, default, bound and rule it has there; the CFG-SCH specs say what each means.

use std::sync::OnceLock;

use serde_json::{Value, json};

use super::engine::{Seg, UNPAIRED_SURROGATE, fmt_num};
use super::js_regex::{NOT_A_PATTERN, js_regexp_problem};
use super::lan::is_lan_entry;
use super::node::*;
use crate::json_text::holds_unpaired_surrogate;

/// The nine emotions (CFG-SCH-007).
pub const EMOTIONS: &[&str] = &[
    "neutral",
    "happy",
    "laugh",
    "surprised",
    "smug",
    "sad",
    "angry",
    "confused",
    "think",
];

/// The log levels `logging.level` accepts, most severe first.
pub const LOG_LEVELS: &[&str] = &["fatal", "error", "warn", "info", "debug", "trace", "silent"];

/// The credentials' dotted paths (CFG-SEC-003, CFG-SEC-016); one `*` segment matches one key of the stored map there.
pub const SECRET_PATHS: &[&str] = &[
    "llm.openai.api_key",
    "llm.claude.api_key",
    "llm.bedrock.access_key_id",
    "llm.bedrock.secret_access_key",
    "vision.obs.password",
    "ears.openai.api_key",
    "ears.nemotron.api_key",
    "ears.kyutai.api_key",
    "voice.openai.api_key",
    "voice.pocket.hf_token",
    "chat.twitch.client_id",
    "chat.twitch.client_secret",
    "chat.twitch.access_token",
    "chat.twitch.refresh_token",
    "chat.youtube.api_key",
    "connections.discord.token",
    "tools.servers.*.token",
];

pub const DEFAULT_VISION_PROMPT: &str = "You watch a live video game stream through a screenshot. Reply with ONE short sentence describing what is happening \
that a co-host would care about: the game, the situation, anything dramatic, funny, or new (menus, deaths, wins, chat on screen). \
No preamble. If nothing meaningful changed versus the previous description, reply exactly: SAME";

pub const BROWSER_EXPRESSION_MAX: usize = 64;

const KOKORO_VOICE: &str = r"^[a-zA-Z0-9_][a-zA-Z0-9_+\-(). ]*$";
const POCKET_VOICE: &str = r"^[A-Za-z0-9_-]+$";
const EARS_SOURCE_TAG: &str = r"^[a-z][a-z0-9-]{0,31}$";
const SOURCE_MESSAGE: &str = "must be http, dir or a source tag matching [a-z][a-z0-9-]{0,31}";
const HOST_NAME: &str = r"^[A-Za-z0-9_](?:[A-Za-z0-9_.-]*[A-Za-z0-9_])?\.?$";
const SERVER_NAME: &str = r"^[a-z][a-z0-9-]{0,31}$";
const TOOL_NAME: &str = r"^[A-Za-z0-9_-]{1,64}$";
const HTTP_HEADER: &str = r"^(?:[!#$%&'*+.^_`|~0-9A-Za-z-]+)?$";
pub const RENDERER_MODEL_NAME: &str = r"^[A-Za-z0-9][A-Za-z0-9 _.-]*\.vrm$";
pub const IMAGE_REFERENCE: &str = r"^(?:[a-z0-9][a-z0-9.-]*:[0-9]+/)?[a-z0-9][a-z0-9._/-]*(?::(?!latest(?:@|$))[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}(?:@sha256:[0-9a-f]{64})?|@sha256:[0-9a-f]{64})$";
const TOOL_FILLER_LINES: [&str; 6] = [
    "Let me check.",
    "Hold on, let me look.",
    "One sec, checking.",
    "Hang on, looking that up.",
    "Give me a moment.",
    "Let me see.",
];

fn is_http_url(u: &str) -> bool {
    url::Url::parse(u).is_ok_and(|p| p.scheme() == "http" || p.scheme() == "https")
}
fn optional_url(u: &str) -> bool {
    u.is_empty() || is_http_url(u)
}
fn is_server_url(u: &str) -> bool {
    url::Url::parse(u).is_ok_and(|p| {
        (p.scheme() == "http" || p.scheme() == "https")
            && p.username().is_empty()
            && p.password().is_none()
    })
}
fn trim_slashes(v: Value, _: &mut Vec<(Vec<Seg>, String)>) -> Value {
    match v {
        Value::String(s) => Value::String(s.trim_end_matches('/').to_string()),
        other => other,
    }
}
fn nonblank(s: &str) -> bool {
    !s.trim().is_empty()
}
/// A text that becomes an argument of a program the app starts: no control character (a NUL would end it, a newline would break a log line).
// @spec CFG-SCH-122
fn no_control(s: &str) -> bool {
    !s.chars().any(char::is_control)
}
fn relative_dir(d: &str) -> bool {
    let drive = d.len() >= 2 && d.as_bytes()[0].is_ascii_alphabetic() && d.as_bytes()[1] == b':';
    !d.is_empty() && !d.starts_with('/') && !drive && !d.split(['/', '\\']).any(|seg| seg == "..")
}
fn http_or_empty(u: &str) -> bool {
    u.is_empty()
        || (u.starts_with("http://") || u.starts_with("https://"))
            && !u.contains(char::is_whitespace)
            && u.split_once("://")
                .is_some_and(|(_, rest)| !rest.is_empty())
}
fn lan_entry(s: &str) -> bool {
    is_lan_entry(s)
}

type Rel = Vec<(Vec<Seg>, String)>;
fn key(k: &str) -> Seg {
    Seg::Key(k.to_string())
}
fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |acc, k| acc.get(*k))
}
fn get_f64(v: &Value, path: &[&str]) -> f64 {
    get(v, path).and_then(Value::as_f64).unwrap_or(f64::NAN)
}
fn js_num(n: f64) -> String {
    fmt_num(n)
}

fn d_str(s: &str) -> Node {
    string().default(json!(s))
}
fn d_bool(b: bool) -> Node {
    boolean().default(json!(b))
}
fn d_pos(n: u64) -> Node {
    int().positive().default(json!(n))
}
fn d_min(m: f64, n: u64) -> Node {
    int().min(m).default(json!(n))
}
fn d_nonneg(n: u64) -> Node {
    int().nonnegative().default(json!(n))
}
fn d_unit(n: f64) -> Node {
    num().min(0.0).max(1.0).default(json!(n))
}
fn port() -> Node {
    int().min(1.0).max(65535.0)
}
fn url_field() -> Node {
    string().check(optional_url, "must be empty or an http or https URL")
}
fn discord_id() -> Node {
    string()
        .num_hint(
            "write the id in quotes: a YAML number cannot hold a 19-digit id without losing digits",
        )
        .default(json!(""))
}
fn image_ref() -> Node {
    string().max(255.0).regex_or_empty(IMAGE_REFERENCE, "must be empty or a Docker image reference with a tag other than latest or a sha256 digest, such as ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126")
}
fn source_list() -> Node {
    array(string().regex(EARS_SOURCE_TAG, SOURCE_MESSAGE))
}

fn module_llm_rule(v: Value, issues: &mut Rel) -> Value {
    let provider = v.get("provider").is_some_and(|p| !p.is_null());
    let model = v.get("model").is_some_and(|m| !m.is_null());
    if provider && !model {
        issues.push((
            vec![key("model")],
            "required when llm.provider is set on a hook (model ids are provider-specific)".into(),
        ));
    }
    v
}

fn module() -> Node {
    object(vec![
        ("kind", choice_or(&["rules", "llm", "http"], "rules")),
        ("url", d_str("")),
        ("timeout_ms", d_pos(8000)),
        (
            "llm",
            object(vec![
                (
                    "provider",
                    choice(&["ollama", "openai", "anthropic", "bedrock"])
                        .pre(Pre::FalsyIsAbsent)
                        .optional(),
                ),
                ("model", string().pre(Pre::FalsyIsAbsent).optional()),
            ])
            .prefault()
            .rule(module_llm_rule),
        ),
    ])
    .prefault()
}

fn tool_allow_rule(v: Value, issues: &mut Rel) -> Value {
    if v.get("acts") == Some(&json!(true)) && v.get("chat") == Some(&json!(true)) {
        issues.push((
            vec![],
            "acts and chat cannot both be true: a tool either acts or speaks in chat".into(),
        ));
    }
    v
}

fn tools() -> Node {
    object(vec![
        (
            "mode",
            choice(&["live", "mock"])
                .pre(Pre::EmptyIsAbsent)
                .default(json!("live")),
        ),
        ("timeout_ms", d_pos(10000)),
        ("confirm_timeout_ms", d_pos(20000)),
        ("max_result_chars", d_min(64.0, 1500)),
        ("max_concurrent", d_min(1.0, 4)),
        ("catalog_ms", d_min(5000.0, 30000)),
        ("max_tools_per_server", d_min(1.0, 32)),
        ("max_tools", d_min(1.0, 64)),
        ("owner_sources", owner_sources().default(json!("all"))),
        (
            "servers",
            record(
                SERVER_NAME,
                object(vec![
                    (
                        "url",
                        string().check(
                            is_server_url,
                            "must be an http or https URL with no user name or password",
                        ),
                    ),
                    (
                        "header",
                        string()
                            .regex(
                                HTTP_HEADER,
                                "must be a valid HTTP header name, or blank for Authorization",
                            )
                            .default(json!("")),
                    ),
                    ("token", d_str("")),
                    ("external", d_bool(false)),
                ]),
            )
            .default(json!({})),
        ),
        (
            "allow",
            record(
                TOOL_NAME,
                object(vec![
                    ("enabled", d_bool(false)),
                    ("acts", d_bool(false)),
                    ("chat", d_bool(false)),
                    ("confirm", d_bool(true)),
                    ("hash", d_str("")),
                    (
                        "effect",
                        choice(&["read", "acts", "unlabelled"]).default(json!("read")),
                    ),
                ])
                .rule(tool_allow_rule),
            )
            .default(json!({})),
        ),
        (
            "timer",
            object(vec![
                ("max_active", d_min(1.0, 5)),
                ("max_minutes", d_min(1.0, 120)),
            ])
            .prefault(),
        ),
        (
            "stream_info",
            object(vec![("cache_ms", d_nonneg(30000))]).prefault(),
        ),
        (
            "reply",
            object(vec![
                ("max_rounds", d_min(1.0, 3)),
                ("max_calls", d_min(1.0, 3)),
                ("budget_ms", d_min(1.0, 30000)),
                ("filler_after_ms", d_nonneg(1500)),
                ("max_tokens", d_min(1.0, 512)),
                (
                    "filler_lines",
                    array(string().min(1.0).max(200.0)).default(json!(TOOL_FILLER_LINES)),
                ),
            ])
            .prefault(),
        ),
    ])
    .prefault()
}

fn logging() -> Node {
    object(vec![
        (
            "level",
            choice(LOG_LEVELS)
                .pre(Pre::EmptyIsAbsent)
                .default(json!("info")),
        ),
        (
            "terminal",
            choice(&["pretty", "json"])
                .pre(Pre::EmptyIsAbsent)
                .default(json!("pretty")),
        ),
        (
            "file",
            object(vec![
                ("enabled", d_bool(true)),
                ("max_size_mb", int().min(1.0).max(1024.0).default(json!(10))),
                ("max_files", int().min(1.0).max(50.0).default(json!(3))),
            ])
            .prefault(),
        ),
    ])
    .prefault()
}

fn dedupe_sources(v: Value, _: &mut Rel) -> Value {
    let Value::Array(items) = v else { return v };
    let mut seen = Vec::new();
    for it in items {
        if !seen.contains(&it) {
            seen.push(it);
        }
    }
    Value::Array(seen)
}

fn brain_rule(v: Value, issues: &mut Rel) -> Value {
    let events = get_f64(&v, &["working_memory_events"]);
    if get_f64(&v, &["working_memory_own_lines"]) >= events {
        issues.push((
            vec![key("working_memory_own_lines")],
            format!("must be less than brain.working_memory_events ({}): the window has to keep room for events other than the co-host's own lines", js_num(events)),
        ));
    }
    let min = get_f64(&v, &["cortex", "clause_min_chars"]);
    if get_f64(&v, &["cortex", "clause_max_chars"]) < min {
        issues.push((
            vec![key("cortex"), key("clause_max_chars")],
            format!(
                "must not be below brain.cortex.clause_min_chars ({})",
                js_num(min)
            ),
        ));
    }
    v
}

fn resolve_voice(mut v: Value, issues: &mut Rel) -> Value {
    let engine = v
        .get("engine")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let voice = v
        .get("voice")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let resolved = if engine == "openai" {
        voice
    } else if engine == "pocket" {
        if voice.is_empty() {
            "alba".to_string()
        } else {
            if !(compiled(POCKET_VOICE).is_match(&voice).unwrap_or(false) || is_http_url(&voice)) {
                issues.push((vec![key("voice")], "must be a Pocket voice name (letters, digits, _ and -) or an http or https URL".into()));
            }
            voice
        }
    } else if voice.is_empty() || engine == "stub" {
        if voice.is_empty() {
            "af_heart".to_string()
        } else {
            voice
        }
    } else {
        if !compiled(KOKORO_VOICE).is_match(&voice).unwrap_or(false) {
            issues.push((
                vec![key("voice")],
                "must be a Kokoro voice name or mix, such as af_heart or af_bella(2)+af_sky".into(),
            ));
        }
        voice
    };
    v["voice"] = Value::String(resolved);
    v
}

fn ears_rule(v: Value, issues: &mut Rel) -> Value {
    let silence = get_f64(&v, &["silence_ms"]);
    if get_f64(&v, &["early", "after_ms"]) >= silence {
        issues.push((
            vec![key("early"), key("after_ms")],
            format!("must be below ears.silence_ms ({})", js_num(silence)),
        ));
    }
    v
}

fn dashboard_rule(v: Value, issues: &mut Rel) -> Value {
    if get_f64(&v, &["port"]) == get_f64(&v, &["lan_port"]) {
        issues.push((vec![key("lan_port")], "must differ from dashboard.port: the full surface and the LAN listener cannot share a port".into()));
    }
    v
}

fn build_config() -> Node {
    let reflex = object(vec![
        (
            "match",
            string().min(1.0).told(js_regexp_problem, NOT_A_PATTERN),
        ),
        (
            "on",
            array(choice(&["chat", "speech", "vision"]))
                .default(json!(["chat", "speech", "vision"])),
        ),
        ("say", array(string().min(1.0)).min_items(1)),
        ("emotion", choice(EMOTIONS).default(json!("surprised"))),
        ("gesture", string().optional()),
        ("cooldown_ms", d_nonneg(30000)),
    ]);
    let note_fields = vec![
        ("dirty_threshold", d_pos(20)),
        ("recent_half_life_days", num().positive().default(json!(7))),
        ("core_half_life_days", num().positive().default(json!(60))),
        ("reinforce", d_unit(0.6)),
        ("promote_mentions", d_pos(3)),
        ("demote_below", d_unit(0.3)),
        ("drop_below", d_unit(0.1)),
        ("returning_strength", d_unit(0.3)),
        ("suppress_similarity", d_unit(0.8)),
        ("capture_min_chars", d_nonneg(8)),
        ("max_notes_per_viewer", d_pos(5)),
        ("max_notes_total", d_pos(15)),
        (
            "sensitive_cooldown_hours",
            num().nonnegative().default(json!(24)),
        ),
        (
            "deleted_retention_days",
            num().positive().default(json!(30)),
        ),
        ("capture", module()),
        ("consolidator", module()),
    ];
    object(vec![
        ("cohost", object(vec![("name", string().min(1.0)), ("streamer", string().min(1.0)), ("timezone", str_def("UTC"))])),
        (
            "llm",
            object(vec![
                ("provider", choice_or(&["ollama", "openai", "anthropic", "bedrock", "mock"], "ollama")),
                ("model", string().min(1.0)),
                ("num_ctx", d_pos(8192)),
                ("temperature", num().min(0.0).max(2.0).default(json!(0.9))),
                ("max_tokens", d_pos(120)),
                ("embed_model", string().min(1.0)),
                ("timeout_ms", d_pos(60000)),
                ("openai", object(vec![("base_url", str_def("https://api.openai.com/v1")), ("api_key", d_str(""))]).prefault()),
                (
                    "claude",
                    object(vec![
                        ("api_key", d_str("")),
                        ("effort", choice_or(&["low", "medium", "high", "xhigh", "max"], "low")),
                        ("max_tokens", d_min(256.0, 2048)),
                        ("fallbacks", d_bool(true)),
                    ])
                    .prefault(),
                ),
                ("bedrock", object(vec![("region", d_str("")), ("access_key_id", d_str("")), ("secret_access_key", d_str(""))]).prefault()),
            ]),
        ),
        (
            "vision",
            object(vec![
                ("enabled", d_bool(false)),
                ("model", d_str("")),
                ("provider", choice_or(&["ollama", "openai", "anthropic", "bedrock", "stub"], "ollama")),
                ("prompt", string().pre(Pre::BlankOrNonString).default(json!(DEFAULT_VISION_PROMPT))),
                ("temperature", num().min(0.0).max(2.0).default(json!(0.2))),
                ("num_predict", d_pos(60)),
                ("jpeg_quality", int().min(1.0).max(100.0).default(json!(70))),
                ("interval_ms", d_pos(8000)),
                ("timeout_ms", d_pos(30000)),
                ("upload_timeout_ms", d_pos(10000)),
                ("upload_max_bytes", d_pos(8388608)),
                (
                    "obs",
                    object(vec![
                        ("host", str_def("host.docker.internal")),
                        ("port", int().default(json!(4455))),
                        ("password", d_str("")),
                        ("source", str_def("Game Capture")),
                        ("width", d_pos(896)),
                    ]),
                ),
            ]),
        ),
        (
            "chat",
            object(vec![
                ("sources", array(choice(&["twitch", "youtube", "fake"])).pre(Pre::Nullish(json!(["twitch"]))).post(dedupe_sources)),
                ("fake", object(vec![("interval_ms", d_pos(8000))]).prefault()),
                (
                    "twitch",
                    object(vec![("channel", d_str("")), ("client_id", d_str("")), ("client_secret", d_str("")), ("access_token", d_str("")), ("refresh_token", d_str(""))]).prefault(),
                ),
                (
                    "youtube",
                    object(vec![
                        ("video", d_str("")),
                        ("api_key", d_str("")),
                        ("transport", choice_or(&["stream", "poll"], "stream")),
                        ("poll_floor_ms", d_min(1000.0, 12000)),
                        ("recheck_ms", d_min(30000.0, 120000)),
                    ])
                    .prefault(),
                ),
                ("ignore_users", array(string()).default(json!([]))),
                ("ignore_prefixes", array(string()).default(json!(["!"]))),
            ]),
        ),
        (
            "brain",
            object(vec![
                ("working_memory_events", d_pos(24)),
                ("working_memory_own_lines", d_min(1.0, 4)),
                ("input_limits", object(vec![("speech_max_chars", d_min(16.0, 1000)), ("vision_max_chars", d_min(16.0, 500))]).prefault()),
                (
                    "salience",
                    object(vec![
                        ("tick_ms", d_pos(1500)),
                        ("trigger_on_speech", d_bool(true)),
                        ("barge_in", d_bool(false)),
                        ("barge_in_sources", source_list().default(json!(["discord"]))),
                        ("barge_in_min_words", d_min(1.0, 2)),
                        ("interject", d_bool(false)),
                        ("interject_chance", d_unit(0.15)),
                        ("interject_yield", d_bool(true)),
                        ("interject_min_gap_ms", d_pos(120000)),
                        ("interject_min_words", d_min(1.0, 4)),
                        ("interject_followup_min_words", d_min(1.0, 3)),
                        ("unresolved_limit_ms", d_pos(4000)),
                        ("cooldown_ms", d_nonneg(6000)),
                        ("thinking_timeout_ms", d_pos(60000)),
                        ("idle_chatter_ms", d_nonneg(90000)),
                        ("reply_on_mention", d_bool(true)),
                        ("reminder_expiry_ms", d_pos(1800000)),
                        ("speak_threshold", num().min(0.0).default(json!(0.6))),
                        ("arousal_bias", d_unit(0.2)),
                        ("module", module()),
                        ("reflexes", array(reflex).default(json!([]))),
                    ])
                    .prefault(),
                ),
                (
                    "affect",
                    object(vec![
                        ("publish_ms", d_pos(2000)),
                        ("half_life_ms", d_pos(45000)),
                        ("baseline_valence", num().min(-1.0).max(1.0).default(json!(0.15))),
                        ("baseline_arousal", d_unit(0.1)),
                        ("republish_ms", d_pos(15000)),
                        ("short_line_chars", d_nonneg(4)),
                        ("count_window_ms", d_pos(30000)),
                        ("nudge_sub_valence", d_unit(0.05)),
                        ("nudge_sub_arousal", d_unit(0.05)),
                        ("nudge_screen_arousal", d_unit(0.08)),
                        ("nudge_said_valence", d_unit(0.08)),
                        ("nudge_said_arousal", d_unit(0.05)),
                        ("module", module()),
                    ])
                    .prefault(),
                ),
                (
                    "memory",
                    object(vec![
                        ("store", choice_or(&["postgres", "memory"], "postgres")),
                        ("embedder", choice_or(&["ollama", "hash"], "ollama")),
                        ("recall_k", d_nonneg(6)),
                        ("min_similarity", d_unit(0.35)),
                        ("regular_messages", d_pos(25)),
                        ("notes", object(note_fields).prefault()),
                    ])
                    .prefault(),
                ),
                (
                    "cortex",
                    object(vec![
                        ("recall_timeout_ms", d_pos(2500)),
                        ("speaking_timeout_ms", d_pos(20000)),
                        ("fallback_ack_chance", d_unit(0.25)),
                        ("hold_limit_ms", d_pos(5000)),
                        ("repeat_similarity", d_unit(0.8)),
                        ("clause_min_chars", d_min(1.0, 24)),
                        ("clause_max_chars", int().default(json!(160))),
                        ("max_clauses", int().min(1.0).max(16.0).default(json!(8))),
                        ("critic", module()),
                    ])
                    .prefault(),
                ),
            ])
            .rule(brain_rule),
        ),
        ("viewer_text", object(vec![("max_chars", d_min(16.0, 500)), ("max_name_chars", d_min(8.0, 40))]).prefault()),
        (
            "voice",
            object(vec![
                ("engine", choice_or(&["kokoro", "openai", "pocket", "stub"], "kokoro")),
                ("voice", d_str("")),
                ("timeout_ms", d_pos(15000)),
                ("speed", num().min(0.25).max(4.0).default(json!(1.05))),
                ("lang_code", choice(&["a", "b", "e", "f", "h", "i", "j", "p", "z"]).pre(Pre::EmptyIsAbsent).optional()),
                ("volume_multiplier", num().min(0.0).max(10.0).optional()),
                (
                    "normalization",
                    object(
                        [
                            "normalize", "unit_normalization", "url_normalization", "email_normalization", "optional_pluralization_normalization",
                            "phone_normalization", "caps_normalization", "replace_remaining_symbols", "remove_emoji",
                        ]
                        .into_iter()
                        .map(|k| (k, boolean().optional()))
                        .collect(),
                    )
                    .prefault(),
                ),
                ("sample_rate", d_pos(24000)),
                ("fallback", object(vec![("lines", array(string().max(200.0).check(nonblank, "must not be empty")).default(json!([])))]).prefault()),
                (
                    "openai",
                    object(vec![("base_url", url_field().post(trim_slashes).default(json!(""))), ("model", d_str("")), ("api_key", d_str(""))]).prefault(),
                ),
                (
                    "pocket",
                    object(vec![("url", url_field().default(json!("http://tts-pocket:8000"))), ("hf_token", d_str(""))]).prefault(),
                ),
            ])
            .post(resolve_voice),
        ),
        (
            "avatar",
            object(vec![
                ("driver", choice_or(&["vtube-studio", "vmc", "browser", "null"], "null")),
                ("fps", d_pos(30)),
                ("smoothing", d_unit(0.25)),
                ("idle_motion", d_bool(true)),
                (
                    "vtube_studio",
                    object(vec![("host", str_def("host.docker.internal")), ("port", int().default(json!(8001))), ("plugin_name", str_def("cohost")), ("plugin_developer", str_def("cohost"))]),
                ),
                ("vmc", object(vec![("host", str_def("host.docker.internal")), ("port", int().default(json!(39539)))])),
            ]),
        ),
        (
            "renderer",
            object(vec![
                (
                    "model",
                    string().max(80.0).regex_or_empty(RENDERER_MODEL_NAME, "must be empty or a .vrm file name: a letter or digit first, then letters, digits, spaces, dots, underscores or hyphens, ending in .vrm").default(json!("")),
                ),
                ("zoom", num().min(0.5).max(3.0).default(json!(1))),
                ("offset_y", num().min(-1.5).max(1.5).default(json!(0))),
                ("turn", num().min(-90.0).max(90.0).default(json!(0))),
            ])
            .prefault(),
        ),
        (
            "ears",
            object(vec![
                ("sources", source_list().optional()),
                ("http", object(vec![("host", string().pre(Pre::Falsy(json!("127.0.0.1")))), ("port", int().min(0.0).max(65535.0).default(json!(8765)))]).prefault()),
                ("dir", object(vec![("path", d_str("")), ("poll_ms", d_pos(1000))]).prefault()),
                ("silence_ms", d_pos(700)),
                ("echo_suppress_sources", source_list().default(json!(["desktop"]))),
                ("echo_tail_ms", d_nonneg(1500)),
                ("vad", object(vec![("engine", choice_or(&["silero", "gap"], "silero")), ("threshold", d_unit(0.5))]).prefault()),
                ("max_utterance_ms", d_pos(15000)),
                ("partials", choice_or(&["on", "off"], "off")),
                ("stt_gpu", d_bool(false)),
                ("partial_step_ms", d_pos(1000)),
                ("min_speech_ms", d_pos(400)),
                ("stt_model", str_def("Systran/faster-whisper-small")),
                ("stt_engine", choice_or(&["speaches", "openai", "nemotron", "kyutai", "stub"], "speaches")),
                ("stt_fallback_engine", choice_or(&["speaches", "openai", "none"], "speaches")),
                ("stt_timeout_ms", d_pos(20000)),
                ("max_stt_sessions", d_min(1.0, 2)),
                ("openai", object(vec![("base_url", url_field().post(trim_slashes).default(json!(""))), ("api_key", d_str(""))]).prefault()),
                ("nemotron", object(vec![("url", url_field().default(json!("http://stt-nemotron:8080"))), ("api_key", d_str(""))]).prefault()),
                (
                    "kyutai",
                    object(vec![
                        ("url", url_field().default(json!("http://stt-kyutai:8080"))),
                        ("api_key", d_str("")),
                        ("end_of_turn", choice_or(&["on", "off"], "off")),
                        ("end_of_turn_threshold", num().gt(0.0).lt(1.0).default(json!(0.5))),
                    ])
                    .prefault(),
                ),
                ("drop_phrases", array(string()).default(json!([]))),
                (
                    "early",
                    object(vec![("enabled", d_bool(false)), ("after_ms", d_min(100.0, 250)), ("max_per_utterance", int().min(1.0).max(5.0).default(json!(2)))]).prefault(),
                ),
            ])
            .rule(ears_rule),
        ),
        (
            "mouth",
            object(vec![
                (
                    "outputs",
                    object(vec![
                        ("discord", object(vec![("enabled", d_bool(true)), ("gain_db", num().min(-40.0).max(12.0).default(json!(0)))]).prefault()),
                        ("dryrun", object(vec![("enabled", d_bool(false)), ("fail_every", d_nonneg(0))]).prefault()),
                        (
                            "file",
                            object(vec![
                                ("enabled", d_bool(false)),
                                ("dir", string().check(relative_dir, "must be a relative path without `..`").default(json!("mouth/outputs"))),
                                ("max_files", d_min(1.0, 100)),
                            ])
                            .prefault(),
                        ),
                        (
                            "http",
                            object(vec![
                                ("enabled", d_bool(false)),
                                ("url", string().check(http_or_empty, "must be empty or an http(s) URL").default(json!(""))),
                                ("timeout_ms", d_pos(5000)),
                                ("retries", d_nonneg(3)),
                                ("max_queue", d_pos(20)),
                            ])
                            .prefault(),
                        ),
                    ])
                    .prefault(),
                ),
                ("fallback", object(vec![("min_interval_ms", d_nonneg(20000))]).prefault()),
            ])
            .prefault(),
        ),
        (
            "connections",
            object(vec![("discord", object(vec![("enabled", d_bool(true)), ("guild_id", discord_id()), ("voice_channel_id", discord_id()), ("token", d_str(""))]).prefault())]).prefault(),
        ),
        (
            "network",
            object(vec![("lan", array(string().check(lan_entry, "must be a host name, an IP address, a dot suffix such as .ts.net, or a CIDR range")).default(json!([])))]).optional(),
        ),
        ("tools", tools()),
        ("logging", logging()),
        (
            "stack",
            object(vec![
                ("gpu", choice_or(&["auto", "on", "off"], "auto")),
                ("images", object(vec![("kokoro", image_ref().default(json!(""))), ("speaches", image_ref().default(json!("")))]).prefault()),
                ("docker_bin", choice_or(&["auto", "docker", "docker.exe"], "auto")),
            ])
            .optional(),
        ),
        (
            "desktop_audio",
            object(vec![
                ("autostart", d_bool(false)),
                ("device", string().max(256.0).check(no_control, "must not hold a control character").default(json!(""))),
            ])
            .prefault(),
        ),
        (
            "dashboard",
            object(vec![
                ("port", port().default(json!(3000))),
                ("lan_port", port().default(json!(3001))),
                (
                    "allowed_hosts",
                    array(string().regex(HOST_NAME, "must be a host name only: no scheme, port or path (for example streampc or streampc.local)")).default(json!([])),
                ),
                (
                    "inject",
                    object(vec![("max_image_bytes", d_pos(8388608)), ("max_audio_bytes", d_pos(26214400)), ("ttl_ms", d_pos(300000))]).prefault(),
                ),
                ("models", object(vec![("max_bytes", int().min(1048576.0).max(1073741824.0).default(json!(104857600)))]).prefault()),
            ])
            .rule(dashboard_rule),
        ),
    ])
}

// @spec CFG-SCH-101, CFG-SCH-121
fn expression_rule(v: Value, issues: &mut Rel) -> Value {
    for (driver, block) in v.as_object().into_iter().flatten() {
        for (name, value) in block.as_object().into_iter().flatten() {
            if holds_unpaired_surrogate(name) {
                issues.push((vec![key(driver), key(name)], UNPAIRED_SURROGATE.to_string()));
            }
            if driver == "browser"
                && name != "gestures"
                && let Value::String(s) = value
                && s.encode_utf16().count() > BROWSER_EXPRESSION_MAX
            {
                issues.push((
                    vec![key("browser"), key(name)],
                    format!("must be at most {BROWSER_EXPRESSION_MAX} characters"),
                ));
            }
        }
    }
    v
}

fn build_expression_map() -> Node {
    record(
        "(?s)^.*$",
        object(vec![("gestures", record("(?s)^.*$", string()).prefault())]).catchall(string()),
    )
    .rule(expression_rule)
}

/// The whole settings schema.
pub fn config_schema() -> &'static Node {
    static SCHEMA: OnceLock<Node> = OnceLock::new();
    SCHEMA.get_or_init(build_config)
}

/// The emotion map's schema (`expressions.yaml`).
pub fn expression_map_schema() -> &'static Node {
    static SCHEMA: OnceLock<Node> = OnceLock::new();
    SCHEMA.get_or_init(build_expression_map)
}

/// The node of a dotted section path (`brain.salience`), or None when the schema has no such section.
pub fn section_node(path: &str) -> Option<&'static Node> {
    let mut node = config_schema();
    for seg in path.split('.') {
        match &node.kind {
            Kind::Object { fields, .. } => node = &fields.iter().find(|(name, _)| *name == seg)?.1,
            _ => return None,
        }
    }
    Some(node)
}

/// The top-level sections of the settings, in schema order.
pub fn config_sections() -> Vec<&'static str> {
    match &config_schema().kind {
        Kind::Object { fields, .. } => fields.iter().map(|(n, _)| *n).collect(),
        _ => Vec::new(),
    }
}

/// The parts of the `brain` section, in schema order.
pub fn brain_sections() -> Vec<&'static str> {
    match section_node("brain").map(|n| &n.kind) {
        Some(Kind::Object { fields, .. }) => fields.iter().map(|(n, _)| *n).collect(),
        _ => Vec::new(),
    }
}
