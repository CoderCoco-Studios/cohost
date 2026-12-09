//! `EventPayloads` of `packages/bus/src/events.ts`, member for member and in the same order, as schemas the interpreter in `schema.rs`
//! reads. A change to that file is a change here; the differential test against the zod schemas and the type-coverage test hold the two
//! together.

use super::json::{Json, Text};
use super::schema::{Absent, Field, ObjectSchema, Rule, Schema};
use cohost_config::schema::sections::EMOTIONS;
use std::collections::HashMap;
use std::sync::OnceLock;

const PLATFORMS: &[&str] = &["twitch", "youtube", "discord"];
const CLAUSE_CUTS: &[&str] = &[
    "repeat", "muted", "busy", "failed", "length", "stopped", "timeout", "vetoed", "tools",
];
const TOOL_ORIGINS: &[&str] = &[
    "speech",
    "guest",
    "chat",
    "vision",
    "reminder",
    "dashboard",
    "idle",
];
const REFUSAL_REASONS: &[&str] = &[
    "unknown_tool",
    "not_enabled",
    "acts_not_allowed",
    "not_approved",
    "definition_changed",
    "origin_not_allowed",
    "invalid_arguments",
    "server_down",
    "busy",
    "denied",
    "unconfirmed",
    "shutdown",
];
const ERROR_REASONS: &[&str] = &["tool_error", "unavailable", "limit"];
/// `[...REFUSAL_REASONS, ...ERROR_REASONS]`, the reasons of a `tool.result`.
const RESULT_REASONS: &[&str] = &[
    "unknown_tool",
    "not_enabled",
    "acts_not_allowed",
    "not_approved",
    "definition_changed",
    "origin_not_allowed",
    "invalid_arguments",
    "server_down",
    "busy",
    "denied",
    "unconfirmed",
    "shutdown",
    "tool_error",
    "unavailable",
    "limit",
];
const CATALOG_REASONS: &[&str] = &[
    "not_enabled",
    "acts_not_allowed",
    "not_approved",
    "changed",
    "server_down",
];
const WITHDRAW_REASONS: &[&str] = &[
    "resumed",
    "muted",
    "paused",
    "forgotten",
    "superseded",
    "timeout",
];

// ------------------------------------------------------------------------------------------------------------ builders

fn req(name: &'static str, schema: Schema) -> Field {
    Field {
        name,
        schema,
        absent: Absent::Required,
    }
}
fn opt(name: &'static str, schema: Schema) -> Field {
    Field {
        name,
        schema,
        absent: Absent::Optional,
    }
}
fn dflt(name: &'static str, schema: Schema, value: bool) -> Field {
    Field {
        name,
        schema,
        absent: Absent::Default(Json::Bool(value)),
    }
}
fn object(fields: Vec<Field>) -> Schema {
    Schema::Object(ObjectSchema {
        fields,
        strict: false,
        rule: None,
    })
}
fn ruled(fields: Vec<Field>, rule: Rule) -> Schema {
    Schema::Object(ObjectSchema {
        fields,
        strict: false,
        rule: Some(rule),
    })
}
fn strict(fields: Vec<Field>, rule: Option<Rule>) -> Schema {
    Schema::Object(ObjectSchema {
        fields,
        strict: true,
        rule,
    })
}
fn num() -> Schema {
    Schema::Num {
        int: false,
        min: None,
        max: None,
        gt: None,
    }
}
fn int() -> Schema {
    Schema::Num {
        int: true,
        min: None,
        max: None,
        gt: None,
    }
}
fn nonneg() -> Schema {
    Schema::Num {
        int: true,
        min: Some(0.0),
        max: None,
        gt: None,
    }
}
fn range(min: f64, max: f64) -> Schema {
    Schema::Num {
        int: false,
        min: Some(min),
        max: Some(max),
        gt: None,
    }
}
fn array(item: Schema) -> Schema {
    Schema::Array {
        item: Box::new(item),
        nonempty: false,
    }
}
fn record(value: Schema) -> Schema {
    Schema::Record(Box::new(value))
}
fn platform() -> Schema {
    Schema::Enum(PLATFORMS)
}
fn emotion() -> Schema {
    Schema::Enum(EMOTIONS)
}

// ----------------------------------------------------------------------------------------------------------- the rules

fn get<'a>(m: &'a [(Text, Json)], key: &str) -> Option<&'a Json> {
    m.iter().find(|(k, _)| k.is(key)).map(|(_, v)| v)
}
fn has(m: &[(Text, Json)], key: &str) -> bool {
    get(m, key).is_some()
}
/// zod's `!d.x` for a string member: absent or empty.
fn blank(m: &[(Text, Json)], key: &str) -> bool {
    !matches!(get(m, key), Some(Json::Str(s)) if !s.is_empty())
}
fn text_of<'a>(m: &'a [(Text, Json)], key: &str) -> Option<&'a str> {
    match get(m, key) {
        Some(Json::Str(s)) => s.as_str(),
        _ => None,
    }
}
fn number_of(m: &[(Text, Json)], key: &str) -> Option<f64> {
    match get(m, key) {
        Some(Json::Num(n)) => Some(*n),
        _ => None,
    }
}

/// `spokenText` and `unsaidText` only with `interrupted`: the issue is on the object.
fn playback_done(m: &[(Text, Json)]) -> Vec<&'static str> {
    if has(m, "interrupted") || (!has(m, "spokenText") && !has(m, "unsaidText")) {
        vec![]
    } else {
        vec![""]
    }
}

/// `messageId` with scope message and `userId` with scope user.
fn removed_names_its_target(m: &[(Text, Json)]) -> Vec<&'static str> {
    match text_of(m, "scope") {
        Some("message") if blank(m, "messageId") => vec!["messageId"],
        Some("user") if blank(m, "userId") => vec!["userId"],
        _ => vec![],
    }
}

/// The closing clause carries `through` (at most `seq`); any other clause carries no `through`, no `cut` and some text. The issues are
/// in the order the refinement reports them.
fn clause_closes_consistently(m: &[(Text, Json)]) -> Vec<&'static str> {
    let mut issues = Vec::new();
    if has(m, "last") {
        match (number_of(m, "through"), number_of(m, "seq")) {
            (None, _) => issues.push("through"),
            (Some(through), Some(seq)) if through > seq => issues.push("through"),
            _ => {}
        }
    } else {
        if has(m, "through") {
            issues.push("through");
        }
        if has(m, "cut") {
            issues.push("cut");
        }
        if text_of(m, "text") == Some("") {
            issues.push("text");
        }
    }
    issues
}

/// A `reason` only with `refused` or `error`, and only one of that status's.
fn result_reason_goes_with_status(m: &[(Text, Json)]) -> Vec<&'static str> {
    let Some(reason) = text_of(m, "reason") else {
        return vec![];
    };
    let allowed: &[&str] = match text_of(m, "status") {
        Some("refused") => REFUSAL_REASONS,
        Some("error") => ERROR_REASONS,
        _ => &[],
    };
    if allowed.contains(&reason) {
        vec![]
    } else {
        vec!["reason"]
    }
}

/// `set_regular` and `link_discord` name the viewer by a key or a name: the issue is on the object.
fn names_a_viewer(m: &[(Text, Json)]) -> Vec<&'static str> {
    if has(m, "key") || has(m, "name") {
        vec![]
    } else {
        vec![""]
    }
}

// ------------------------------------------------------------------------------------------------------ shared shapes

fn timing() -> Schema {
    object(
        [
            "audioEndedAt",
            "heardAt",
            "capturedAt",
            "describedAt",
            "focusedAt",
            "llmStartedAt",
            "llmEndedAt",
            "criticEndedAt",
            "closedAt",
            "confirmedAt",
            "heldAt",
            "toolStartedAt",
            "toolEndedAt",
        ]
        .into_iter()
        .map(|name| opt(name, nonneg()))
        .collect(),
    )
}

fn focus_ref() -> Schema {
    object(vec![
        req(
            "kind",
            Schema::Enum(&["chat", "speech", "vision", "reminder"]),
        ),
        opt("source", Schema::Str),
        opt("who", Schema::Str),
        opt("platform", platform()),
        opt("userId", Schema::Str),
        opt("speakerId", Schema::Str),
        req("text", Schema::Str),
        dflt("mention", Schema::Bool, false),
        opt("eventId", Schema::Str),
    ])
}

fn viewer_ref() -> Schema {
    object(vec![
        req("user", Schema::Str),
        opt("platform", platform()),
        opt("userId", Schema::Str),
        opt("speakerId", Schema::Str),
    ])
}

fn playback_report_fields() -> Vec<Field> {
    vec![
        req("id", Schema::Str),
        req("seq", nonneg()),
        req("sink", Schema::Str),
        opt("preview", Schema::True),
    ]
}

fn line_route() -> Schema {
    array(Schema::Str)
}

pub(super) fn routing_patch() -> Schema {
    record(strict(
        vec![
            opt("enabled", Schema::Bool),
            opt("gain_db", range(-40.0, 12.0)),
        ],
        None,
    ))
}

/// The members shared by the injected-test events.
fn injected() -> Vec<Field> {
    vec![opt("injected", Schema::Bool), opt("remember", Schema::Bool)]
}

fn viewers_op(op: &'static str, mut rest: Vec<Field>, rule: Option<Rule>) -> Schema {
    let mut fields = vec![req("id", Schema::Str), req("op", Schema::Lit(op))];
    fields.append(&mut rest);
    match rule {
        Some(rule) => ruled(fields, rule),
        None => object(fields),
    }
}

/// The members `tool.request` and `tool.confirm` share, then the ones that follow them in each.
fn tool_call(rest: Vec<Field>) -> Vec<Field> {
    let mut fields = vec![
        req("id", Schema::Str),
        req("tool", Schema::ToolName),
        req("arguments", record(Schema::Unknown)),
        req("origin", Schema::Enum(TOOL_ORIGINS)),
    ];
    fields.extend(rest);
    fields
}

// ---------------------------------------------------------------------------------------------------------- the table

fn build() -> Vec<(&'static str, Schema)> {
    let mut say_like = vec![
        req("id", Schema::Str),
        req("text", Schema::Str),
        req("emotion", emotion()),
        opt("gesture", Schema::Str),
        opt("reason", Schema::Str),
        opt("route", line_route()),
        opt("voice", Schema::NonEmptyStr),
        opt("speed", range(0.25, 4.0)),
        opt("preview", Schema::True),
        opt("timing", timing()),
    ];
    say_like.extend(injected());
    say_like.push(opt("more", Schema::True));
    say_like.push(opt("interjected", Schema::True));

    let mut heard = vec![
        req("speaker", Schema::Str),
        opt("speakerId", Schema::Str),
        req("text", Schema::Str),
        req("durationMs", num()),
        opt("timing", timing()),
        opt("source", Schema::Str),
        opt("utteranceId", Schema::Str),
        opt("earlySeq", nonneg()),
        opt("earlySttMs", nonneg()),
        opt("earlyLate", Schema::True),
    ];
    heard.extend(injected());

    let mut chat = vec![
        req("platform", platform()),
        req("user", Schema::Str),
        opt("userId", Schema::Str),
        opt("messageId", Schema::Str),
        req("text", Schema::Str),
        dflt("isMod", Schema::Bool, false),
        dflt("isSub", Schema::Bool, false),
        dflt("mentionsCohost", Schema::Bool, false),
    ];
    chat.extend(injected());

    let mut vision = vec![
        req("text", Schema::Str),
        dflt("changed", Schema::Bool, true),
        opt("timing", timing()),
    ];
    vision.extend(injected());

    let mut focus = vec![
        req("reason", Schema::Str),
        req("score", num()),
        opt("focus", focus_ref()),
        opt("provisional", Schema::True),
        opt("seq", nonneg()),
        opt("utteranceId", Schema::Str),
        opt("timing", timing()),
    ];
    focus.extend(injected());

    let mut confirm = vec![
        req("utteranceId", Schema::Str),
        req("seq", nonneg()),
        req("outcome", Schema::Lit("confirm")),
        opt("reason", Schema::Str),
        opt("interjected", Schema::True),
        opt("score", num()),
        opt("focus", focus_ref()),
    ];
    confirm.extend(injected());
    confirm.push(opt("timing", timing()));

    let mut done = playback_report_fields();
    done.extend([
        opt("interrupted", Schema::True),
        opt("final", Schema::True),
        opt("spokenText", Schema::Str),
        opt("unsaidText", Schema::Str),
    ]);

    vec![
        ("chat.message", object(chat)),
        (
            "chat.removed",
            ruled(
                vec![
                    req("platform", platform()),
                    req("scope", Schema::Enum(&["message", "user", "all"])),
                    opt("messageId", Schema::Str),
                    opt("userId", Schema::Str),
                    opt("reason", Schema::Str),
                ],
                removed_names_its_target,
            ),
        ),
        ("vision.summary", object(vision)),
        ("speech.heard", object(heard)),
        (
            "speech.partial",
            object(vec![
                req("speaker", Schema::Str),
                opt("speakerId", Schema::Str),
                req("source", Schema::Str),
                req("text", Schema::Str),
                req("utteranceId", Schema::Str),
                req("seq", nonneg()),
                opt("timing", timing()),
            ]),
        ),
        (
            "speech.early",
            object(vec![
                req("speaker", Schema::Str),
                opt("speakerId", Schema::Str),
                req("source", Schema::Str),
                req("text", Schema::Str),
                req("utteranceId", Schema::Str),
                req("seq", nonneg()),
                req("sttMs", nonneg()),
                opt("timing", timing()),
            ]),
        ),
        (
            "speech.retracted",
            object(vec![
                req("speaker", Schema::Str),
                opt("speakerId", Schema::Str),
                req("source", Schema::Str),
                req("utteranceId", Schema::Str),
                req("seq", nonneg()),
            ]),
        ),
        ("brain.say", object(say_like)),
        (
            "brain.clause",
            strict(
                vec![
                    req("id", Schema::Str),
                    req(
                        "seq",
                        Schema::Num {
                            int: true,
                            min: Some(1.0),
                            max: None,
                            gt: None,
                        },
                    ),
                    req("text", Schema::Str),
                    opt("last", Schema::True),
                    opt("through", nonneg()),
                    opt("cut", Schema::Enum(CLAUSE_CUTS)),
                ],
                Some(clause_closes_consistently),
            ),
        ),
        (
            "brain.status",
            object(vec![
                req(
                    "state",
                    Schema::Enum(&["idle", "thinking", "speaking", "muted"]),
                ),
                opt("detail", Schema::Str),
            ]),
        ),
        ("attention.focus", object(focus)),
        (
            "attention.resolve",
            Schema::Disc {
                key: "outcome",
                options: vec![
                    ("confirm", object(confirm)),
                    (
                        "withdraw",
                        object(vec![
                            req("utteranceId", Schema::Str),
                            req("seq", nonneg()),
                            req("outcome", Schema::Lit("withdraw")),
                            opt("reason", Schema::Enum(WITHDRAW_REASONS)),
                            opt("interjected", Schema::True),
                            opt("timing", timing()),
                        ]),
                    ),
                ],
            },
        ),
        (
            "affect.state",
            object(vec![
                req("valence", range(-1.0, 1.0)),
                req("arousal", range(0.0, 1.0)),
                req("mood", emotion()),
                opt("cause", Schema::Str),
            ]),
        ),
        (
            "memory.recall.request",
            object(vec![
                req("id", Schema::Str),
                req("query", Schema::Str),
                opt(
                    "k",
                    Schema::Num {
                        int: true,
                        min: None,
                        max: None,
                        gt: Some(0.0),
                    },
                ),
            ]),
        ),
        (
            "memory.recall.reply",
            object(vec![
                req("id", Schema::Str),
                req(
                    "memories",
                    array(object(vec![
                        req("ts", num()),
                        req("kind", Schema::Enum(&["chat", "speech", "self", "note"])),
                        req("who", Schema::Str),
                        req("text", Schema::Str),
                        opt("similarity", num()),
                    ])),
                ),
            ]),
        ),
        (
            "memory.viewer",
            object(vec![
                req("user", Schema::Str),
                opt("platform", platform()),
                opt("userId", Schema::Str),
                req("isNew", Schema::Bool),
                req("msgCount", int()),
                req("regular", Schema::Bool),
            ]),
        ),
        (
            "memory.notes.request",
            object(vec![
                req("id", Schema::Str),
                req(
                    "viewers",
                    Schema::Array {
                        item: Box::new(viewer_ref()),
                        nonempty: true,
                    },
                ),
            ]),
        ),
        (
            "memory.notes.reply",
            object(vec![
                req("id", Schema::Str),
                req(
                    "viewers",
                    array(object(vec![
                        req("user", Schema::Str),
                        opt("platform", platform()),
                        opt("userId", Schema::Str),
                        opt("speakerId", Schema::Str),
                        req("regular", Schema::Bool),
                        req("msgCount", int()),
                        req(
                            "notes",
                            array(object(vec![
                                req("layer", Schema::Enum(&["core", "recent"])),
                                req("category", Schema::Enum(&["general", "health", "family"])),
                                opt("text", Schema::Str),
                                opt("hint", Schema::Str),
                                req("strength", range(0.0, 1.0)),
                            ])),
                        ),
                    ])),
                ),
            ]),
        ),
        (
            "memory.viewers.request",
            Schema::Union(vec![
                viewers_op("list", vec![opt("query", Schema::Str)], None),
                viewers_op("get", vec![req("key", Schema::Str)], None),
                viewers_op(
                    "delete_note",
                    vec![req("noteId", Schema::Str), opt("reason", Schema::Str)],
                    None,
                ),
                viewers_op("restore", vec![req("deletionId", Schema::Str)], None),
                viewers_op(
                    "clear",
                    vec![req("key", Schema::Str), opt("reason", Schema::Str)],
                    None,
                ),
                viewers_op(
                    "set_regular",
                    vec![
                        req("regular", Schema::Bool),
                        opt("key", Schema::Str),
                        opt("name", Schema::NonEmptyStr),
                    ],
                    Some(names_a_viewer),
                ),
                viewers_op(
                    "link_discord",
                    vec![
                        req("discordId", Schema::NonEmptyStr),
                        opt("key", Schema::Str),
                        opt("name", Schema::NonEmptyStr),
                    ],
                    Some(names_a_viewer),
                ),
                viewers_op(
                    "unlink_discord",
                    vec![req("discordId", Schema::NonEmptyStr)],
                    None,
                ),
            ]),
        ),
        (
            "memory.viewers.reply",
            object(vec![
                req("id", Schema::Str),
                req("ok", Schema::Bool),
                opt("error", Schema::Enum(&["not_found", "failed"])),
                opt("detail", Schema::Str),
                opt("data", Schema::Unknown),
            ]),
        ),
        (
            "voice.utterance",
            object(vec![
                req("id", Schema::Str),
                req("seq", nonneg()),
                req("text", Schema::Str),
                req("emotion", emotion()),
                opt("gesture", Schema::Str),
                opt("route", line_route()),
                opt("preview", Schema::True),
                req("durationMs", num()),
                req("envelopeHz", num()),
                req("envelope", array(num())),
                req("audioUrl", Schema::Str),
                req("sampleRate", num()),
                opt("more", Schema::True),
            ]),
        ),
        ("voice.playing", object(playback_report_fields())),
        ("voice.done", ruled(done, playback_done)),
        (
            "voice.stop",
            object(vec![
                req("reason", Schema::Str),
                opt("ids", array(Schema::Str)),
            ]),
        ),
        (
            "voice.failed",
            object(vec![
                req("id", Schema::Str),
                req("seq", nonneg()),
                req("sink", Schema::Str),
                req("reason", Schema::Str),
                opt(
                    "fallback",
                    object(vec![req("clip", Schema::Str), req("text", Schema::Str)]),
                ),
                opt("preview", Schema::True),
            ]),
        ),
        (
            "avatar.state",
            object(vec![
                req("emotion", emotion()),
                req("intensity", range(0.0, 1.0)),
                req("mouthOpen", range(0.0, 1.0)),
                req("mouthSmile", range(0.0, 1.0)),
                req("headX", range(-90.0, 90.0)),
                req("headY", range(-90.0, 90.0)),
                req("headZ", range(-90.0, 90.0)),
                req("eyeX", range(-1.0, 1.0)),
                req("eyeY", range(-1.0, 1.0)),
                req("blink", range(0.0, 1.0)),
                req("driver", Schema::Str),
                req("connected", Schema::Bool),
            ]),
        ),
        (
            "control",
            object(vec![
                req(
                    "cmd",
                    Schema::Enum(&[
                        "mute",
                        "unmute",
                        "say",
                        "forget_context",
                        "reload_personality",
                        "pause",
                        "resume",
                        "set_routing",
                    ]),
                ),
                opt("text", Schema::Str),
                opt("target", Schema::Str),
                opt("routing", routing_patch()),
                opt("route", line_route()),
                opt("id", Schema::Uuid4),
                opt("voice", Schema::NonEmptyStr),
                opt("speed", range(0.25, 4.0)),
                opt("preview", Schema::True),
            ]),
        ),
        (
            "inject.request",
            object(vec![
                req("id", Schema::Str),
                req(
                    "target",
                    Schema::Enum(&["eyes", "ears", "chat", "connector-discord", "tools"]),
                ),
                req("kind", Schema::Enum(&["image", "audio", "text"])),
                opt("uploadId", Schema::Str),
                opt("contentType", Schema::Str),
                opt("text", Schema::Str),
                opt(
                    "meta",
                    object(vec![
                        opt("user", Schema::Str),
                        opt("platform", platform()),
                        opt("isMod", Schema::Bool),
                        opt("isSub", Schema::Bool),
                        opt("source", Schema::Str),
                    ]),
                ),
                req("remember", Schema::Bool),
            ]),
        ),
        (
            "inject.result",
            object(vec![
                req("id", Schema::Str),
                req("ok", Schema::Bool),
                opt("detail", Schema::Str),
                opt("eventId", Schema::Str),
            ]),
        ),
        (
            "tool.request",
            object(tool_call(vec![
                req(
                    "round",
                    Schema::Num {
                        int: true,
                        min: Some(1.0),
                        max: None,
                        gt: None,
                    },
                ),
                req("listed", Schema::Bool),
                opt("injected", Schema::Bool),
            ])),
        ),
        (
            "tool.result",
            ruled(
                vec![
                    req("id", Schema::Str),
                    req("tool", Schema::ToolName),
                    req(
                        "status",
                        Schema::Enum(&["ok", "error", "timeout", "refused"]),
                    ),
                    opt("reason", Schema::Enum(RESULT_REASONS)),
                    req("content", Schema::Str),
                    req("durationMs", nonneg()),
                    opt("truncated", Schema::True),
                    opt("mock", Schema::True),
                ],
                result_reason_goes_with_status,
            ),
        ),
        (
            "tool.catalog",
            object(vec![
                req(
                    "intervalMs",
                    Schema::Num {
                        int: true,
                        min: None,
                        max: None,
                        gt: Some(0.0),
                    },
                ),
                req("mode", Schema::Enum(&["live", "mock"])),
                req(
                    "servers",
                    array(object(vec![
                        req("name", Schema::Str),
                        req("state", Schema::Enum(&["ok", "down", "auth", "mock"])),
                        req("external", Schema::Bool),
                        req("left_out", nonneg()),
                        opt("detail", Schema::Str),
                    ])),
                ),
                req(
                    "tools",
                    array(object(vec![
                        req("name", Schema::Str),
                        req("description", Schema::Str),
                        req("parameters", record(Schema::Unknown)),
                        req("label", Schema::Enum(&["read", "acts", "unlabelled"])),
                        req("effect", Schema::Enum(&["read", "acts"])),
                        req("enabled", Schema::Bool),
                        req("acts", Schema::Bool),
                        req("chat", Schema::Bool),
                        req("confirm", Schema::Bool),
                        req("offered", Schema::Bool),
                        opt("server", Schema::Str),
                        opt("title", Schema::Str),
                        opt("hash", Schema::Str),
                        opt("reason", Schema::Enum(CATALOG_REASONS)),
                    ])),
                ),
            ]),
        ),
        (
            "tool.timer",
            object(vec![
                req("id", Schema::Str),
                req("note", Schema::Str),
                req("setAt", int()),
                req("dueAt", int()),
                opt("missed", Schema::True),
            ]),
        ),
        (
            "tool.confirm",
            object(tool_call(vec![req("expiresAt", int())])),
        ),
        (
            "tool.answer",
            object(vec![req("id", Schema::Str), req("allow", Schema::Bool)]),
        ),
        (
            "service.lifecycle",
            object(vec![
                req("service", Schema::Str),
                req("action", Schema::Enum(&["start", "stop", "restart"])),
                req("by", Schema::Str),
                req("ok", Schema::Bool),
                opt("detail", Schema::Str),
            ]),
        ),
        (
            "service.heartbeat",
            object(vec![
                req("service", Schema::Str),
                req("instance", Schema::Str),
                req("pid", int()),
                req("version", Schema::Str),
                req("startedAt", num()),
                req(
                    "state",
                    Schema::Enum(&["starting", "ready", "degraded", "stopping"]),
                ),
                req("deps", record(Schema::Enum(&["ok", "down", "n/a"]))),
                req("mode", Schema::Str),
                opt("detail", Schema::Str),
                req(
                    "intervalMs",
                    Schema::Num {
                        int: true,
                        min: None,
                        max: None,
                        gt: Some(0.0),
                    },
                ),
            ]),
        ),
    ]
}

static TABLE: OnceLock<Vec<(&'static str, Schema)>> = OnceLock::new();
static BY_NAME: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();

/// Every event type with its schema, in the order of `EventPayloads`.
pub fn table() -> &'static [(&'static str, Schema)] {
    TABLE.get_or_init(build)
}

/// The schema of an event type.
pub fn schema_of(event_type: &str) -> Option<&'static Schema> {
    let by_name = BY_NAME.get_or_init(|| {
        table()
            .iter()
            .enumerate()
            .map(|(i, (name, _))| (*name, i))
            .collect()
    });
    by_name.get(event_type).map(|i| &table()[*i].1)
}
