//! The service manifest: the ONLY source of ids, Compose names, pnpm filters and consumer groups the runtime may act on. Nothing from a
//! request reaches an argv except by picking an entry from this list (CTRL-MANIFEST-004). Each unit's settings declarations come from
//! `cohost_config::units::UNIT_SETTINGS`, the copy the store reads too; this module adds the runtime fields.

use cohost_config::units::UNIT_SETTINGS;
use serde_json::{Value, json};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartMode {
    Resume,
    Fresh,
}

impl StartMode {
    pub fn as_str(self) -> &'static str {
        match self {
            StartMode::Resume => "resume",
            StartMode::Fresh => "fresh",
        }
    }

    pub fn parse(s: &str) -> Option<StartMode> {
        match s {
            "resume" => Some(StartMode::Resume),
            "fresh" => Some(StartMode::Fresh),
            _ => None,
        }
    }
}

/// What the dashboard may feed a unit and which events show its reaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitTest {
    pub inputs: &'static [&'static str],
    pub observe: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceDef {
    /// The service name: the heartbeat `service`, the Compose service name and the id every API takes.
    pub id: &'static str,
    pub compose_name: &'static str,
    /// The pnpm workspace filter, e.g. `@cohost/cortex`; `None` for a Compose-only unit.
    pub pnpm_filter: Option<&'static str>,
    /// The consumer groups on `cohost:events` that a fresh start resets to `$`.
    pub groups: &'static [&'static str],
    pub default_mode: StartMode,
    /// `redis` and `postgres`: refused unless the program was started with `--advanced` (CTRL-GUARD-003).
    pub infra: bool,
    /// The units an isolated start also starts, transitively; never applied to a restart or a stop.
    pub requires: &'static [&'static str],
    /// The isolation preset: override names (CFG-ISO-006) to values, in order.
    pub isolated_env: &'static [(&'static str, &'static str)],
    pub config: &'static [&'static str],
    pub secrets: &'static [&'static str],
    pub documents: &'static [&'static str],
    pub state_key: bool,
    pub uses: &'static [&'static str],
    pub pause: bool,
    pub test: UnitTest,
}

/// The runtime fields a manifest entry sets; the rest take the defaults of `svc`.
#[derive(Clone, Copy)]
struct Fields {
    groups: &'static [&'static str],
    fresh: bool,
    infra: bool,
    requires: &'static [&'static str],
    isolated_env: &'static [(&'static str, &'static str)],
    uses: &'static [&'static str],
    pause: bool,
    test: UnitTest,
}

const NONE: Fields = Fields {
    groups: &[],
    fresh: false,
    infra: false,
    requires: &[],
    isolated_env: &[],
    uses: &[],
    pause: false,
    test: UnitTest {
        inputs: &[],
        observe: &[],
    },
};

const fn t(inputs: &'static [&'static str], observe: &'static [&'static str]) -> UnitTest {
    UnitTest { inputs, observe }
}

fn svc(id: &'static str, f: Fields) -> ServiceDef {
    let u = UNIT_SETTINGS
        .iter()
        .find(|u| u.id == id)
        .unwrap_or_else(|| {
            panic!("manifest unit {id} has no entry in UNIT_SETTINGS (cohost-config)")
        });
    ServiceDef {
        id,
        compose_name: u.compose_name,
        pnpm_filter: Some(Box::leak(format!("@cohost/{id}").into_boxed_str())),
        groups: f.groups,
        default_mode: if f.fresh {
            StartMode::Fresh
        } else {
            StartMode::Resume
        },
        infra: f.infra,
        requires: f.requires,
        isolated_env: f.isolated_env,
        config: u.config,
        secrets: u.secrets,
        documents: u.documents,
        state_key: u.state_key,
        uses: f.uses,
        pause: f.pause,
        test: f.test,
    }
}

fn compose(id: &'static str, f: Fields) -> ServiceDef {
    ServiceDef {
        pnpm_filter: None,
        ..svc(id, f)
    }
}

fn build() -> Vec<ServiceDef> {
    vec![
        svc(
            "chat",
            Fields {
                groups: &["chat"],
                fresh: true,
                isolated_env: &[("CHAT_SOURCES", "[fake]")],
                test: t(&["text"], &["chat.message", "inject.result"]),
                ..NONE
            },
        ),
        svc(
            "salience",
            Fields {
                groups: &["salience"],
                fresh: true,
                uses: &["affect", "cortex"],
                pause: true,
                test: t(
                    &["chat.message", "speech.heard", "vision.summary"],
                    &["attention.focus", "brain.say"],
                ),
                ..NONE
            },
        ),
        svc(
            "affect",
            Fields {
                groups: &["affect"],
                fresh: true,
                pause: true,
                test: t(
                    &[
                        "chat.message",
                        "speech.heard",
                        "vision.summary",
                        "brain.say",
                    ],
                    &["affect.state"],
                ),
                ..NONE
            },
        ),
        svc(
            "memory",
            Fields {
                groups: &["memory", "memory-recall", "memory-notes"],
                isolated_env: &[("MEMORY_STORE", "memory"), ("MEMORY_EMBEDDER", "hash")],
                test: t(
                    &["chat.message", "memory.recall.request"],
                    &["memory.recall.reply", "memory.viewer"],
                ),
                ..NONE
            },
        ),
        svc(
            "cortex",
            Fields {
                requires: &["salience", "affect"],
                groups: &["cortex"],
                fresh: true,
                isolated_env: &[("LLM_PROVIDER", "mock")],
                uses: &["salience", "affect", "memory", "tools"],
                pause: true,
                test: t(&["attention.focus"], &["brain.status", "brain.say"]),
                ..NONE
            },
        ),
        // The tool-calling unit: it answers a tool call from cortex over the bus and reads no model server. Its isolated start
        // uses canned results and brings up no other unit.
        svc(
            "tools",
            Fields {
                groups: &["tools"],
                fresh: true,
                isolated_env: &[("TOOLS_MODE", "mock")],
                uses: &["memory"],
                test: t(&["text"], &["tool.result", "inject.result"]),
                ..NONE
            },
        ),
        svc(
            "voice",
            Fields {
                groups: &["voice"],
                fresh: true,
                isolated_env: &[("VOICE_ENGINE", "stub")],
                test: t(
                    &["brain.say"],
                    &["voice.utterance", "voice.playing", "voice.done"],
                ),
                ..NONE
            },
        ),
        svc(
            "avatar",
            Fields {
                groups: &["avatar"],
                fresh: true,
                isolated_env: &[("AVATAR_DRIVER", "null")],
                uses: &["voice"],
                test: t(&["brain.say", "affect.state"], &["avatar.state"]),
                ..NONE
            },
        ),
        svc(
            "eyes",
            Fields {
                groups: &["eyes"],
                fresh: true,
                isolated_env: &[("VISION_ENABLED", "false"), ("VISION_PROVIDER", "stub")],
                test: t(&["image"], &["vision.summary", "inject.result"]),
                ..NONE
            },
        ),
        svc(
            "ears",
            Fields {
                groups: &["ears"],
                fresh: true,
                isolated_env: &[("EARS_SOURCES", "[]"), ("EARS_STT_ENGINE", "stub")],
                test: t(&["audio"], &["speech.heard", "inject.result"]),
                ..NONE
            },
        ),
        svc(
            "mouth",
            Fields {
                groups: &["mouth"],
                fresh: true,
                isolated_env: &[
                    ("MOUTH_DISCORD_ENABLED", "false"),
                    ("MOUTH_DRYRUN_ENABLED", "true"),
                ],
                uses: &["voice"],
                test: t(
                    &["brain.say"],
                    &["voice.playing", "voice.done", "voice.failed"],
                ),
                ..NONE
            },
        ),
        // The Discord connector: its unit id is the process name, `discord` is its connector id, tags and config section. Its one
        // group is its `inject.request` subscription's.
        svc(
            "connector-discord",
            Fields {
                groups: &["connector-discord"],
                fresh: true,
                isolated_env: &[("CONNECTIONS_DISCORD_ENABLED", "false")],
                test: t(&["audio"], &["inject.result"]),
                ..NONE
            },
        ),
        compose(
            "redis",
            Fields {
                infra: true,
                ..NONE
            },
        ),
        compose(
            "postgres",
            Fields {
                infra: true,
                ..NONE
            },
        ),
        compose("ollama", NONE),
        compose("tts", NONE),
        compose("stt", NONE),
        // The optional speech engine servers (profiles pocket, nemotron, kyutai): no unit uses or requires them (CTRL-MANIFEST-006).
        compose("tts-pocket", NONE),
        compose("stt-nemotron", NONE),
        compose("stt-kyutai", NONE),
    ]
}

/// The manifest, every controllable unit in order.
// @spec CTRL-MANIFEST-001, CTRL-MANIFEST-002, CTRL-MANIFEST-003, CTRL-GUARD-008, CTRL-MANIFEST-006, MOD-MAN-001, MOD-MAN-002, MOD-MAN-003, MOD-MAN-004, MOD-MAN-005, MOD-MAN-013, MOD-MAN-014, MOD-MAN-015, MOD-MAN-016, MOD-MAN-017
pub fn service_manifest() -> &'static [ServiceDef] {
    static M: OnceLock<Vec<ServiceDef>> = OnceLock::new();
    M.get_or_init(build)
}

/// The unit `id` names, exactly; any other string (a crafted one included) is `None`.
// @spec CTRL-MANIFEST-004
pub fn find_service(id: &str) -> Option<&'static ServiceDef> {
    find_in(service_manifest(), id)
}

pub fn find_in<'a>(manifest: &'a [ServiceDef], id: &str) -> Option<&'a ServiceDef> {
    manifest.iter().find(|s| s.id == id)
}

/// The ids of the application units (those with a pnpm filter, which publish a heartbeat): the one list the health tracker's known
/// names and `cohostctl status` use. The host-run dashboard is not a unit.
// @spec CTRL-MANIFEST-005, MOD-MAN-006
pub fn app_service_ids() -> Vec<&'static str> {
    service_manifest()
        .iter()
        .filter(|s| s.pnpm_filter.is_some())
        .map(|s| s.id)
        .collect()
}

/// The public face of the units, as `GET /services/manifest` lists it: no argv material, no Compose or pnpm names.
pub fn unit_descriptors() -> Value {
    Value::Array(
        service_manifest()
            .iter()
            .map(|s| {
                json!({
                    "id": s.id, "config": s.config, "uses": s.uses, "requires": s.requires, "pause": s.pause,
                    "test": {"inputs": s.test.inputs, "observe": s.test.observe},
                    "infra": s.infra, "defaultMode": s.default_mode.as_str(),
                })
            })
            .collect(),
    )
}

/// The name of the file `control_manifest_json` is written to, in `build/native/`.
pub const CONTROL_MANIFEST_FILE: &str = "control.manifest.json";

/// One unit with every field, under the names the TypeScript readers use; a Compose-only unit has no `pnpmFilter` key.
fn unit_json(s: &ServiceDef) -> Value {
    let mut unit = serde_json::Map::new();
    unit.insert("id".into(), json!(s.id));
    unit.insert("composeName".into(), json!(s.compose_name));
    if let Some(filter) = s.pnpm_filter {
        unit.insert("pnpmFilter".into(), json!(filter));
    }
    unit.insert("groups".into(), json!(s.groups));
    unit.insert("defaultMode".into(), json!(s.default_mode.as_str()));
    unit.insert("infra".into(), json!(s.infra));
    unit.insert("requires".into(), json!(s.requires));
    let env: serde_json::Map<String, Value> = s
        .isolated_env
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
    unit.insert("isolatedEnv".into(), Value::Object(env));
    unit.insert("config".into(), json!(s.config));
    unit.insert("secrets".into(), json!(s.secrets));
    unit.insert("documents".into(), json!(s.documents));
    unit.insert("stateKey".into(), json!(s.state_key));
    unit.insert("uses".into(), json!(s.uses));
    unit.insert("pause".into(), json!(s.pause));
    unit.insert(
        "test".into(),
        json!({"inputs": s.test.inputs, "observe": s.test.observe}),
    );
    Value::Object(unit)
}

/// The text of `control.manifest.json`, what a TypeScript test or a fixture of the dashboard UI reads of this crate: `units` (the whole
/// manifest in order), `descriptors` (`unit_descriptors`), `appServiceIds`, `oneShots` and `dockerPrograms`. It holds nothing of the
/// machine, the settings store or the time, so it is the same text for every build of one commit.
// @spec CTRL-MANIFEST-007
pub fn control_manifest_json() -> String {
    let doc = json!({
        "units": service_manifest().iter().map(unit_json).collect::<Vec<_>>(),
        "descriptors": unit_descriptors(),
        "appServiceIds": app_service_ids(),
        "oneShots": crate::stack::ONE_SHOTS,
        "dockerPrograms": crate::docker::DOCKER_PROGRAMS,
    });
    let mut text = serde_json::to_string_pretty(&doc).expect("a JSON value serialises");
    text.push('\n');
    text
}

/// Writes `control.manifest.json` into `dir`, which is created when it does not exist, replacing what the file held; the path written.
// @spec CTRL-MANIFEST-007
pub fn write_control_manifest(dir: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(CONTROL_MANIFEST_FILE);
    std::fs::write(&path, control_manifest_json())?;
    Ok(path)
}
