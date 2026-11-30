//! What each unit of the control plane's manifest may read of the settings: its sections, credentials and documents
//! (module-contract MOD-MAN-002, MOD-MAN-015 to MOD-MAN-017). Data only, so the store and the control plane read the one copy.

use serde_json::{Value, json};

/// The settings declarations of one unit.
pub struct UnitSettings {
    pub id: &'static str,
    pub compose_name: &'static str,
    pub config: &'static [&'static str],
    pub secrets: &'static [&'static str],
    pub documents: &'static [&'static str],
    pub state_key: bool,
}

const LLM_SECRETS: &[&str] = &[
    "llm.openai.api_key",
    "llm.claude.api_key",
    "llm.bedrock.access_key_id",
    "llm.bedrock.secret_access_key",
];

const fn unit(
    id: &'static str,
    config: &'static [&'static str],
    secrets: &'static [&'static str],
    documents: &'static [&'static str],
    state_key: bool,
) -> UnitSettings {
    UnitSettings {
        id,
        compose_name: id,
        config,
        secrets,
        documents,
        state_key,
    }
}

const EYES_SECRETS: &[&str] = &[
    "vision.obs.password",
    "llm.openai.api_key",
    "llm.claude.api_key",
    "llm.bedrock.access_key_id",
    "llm.bedrock.secret_access_key",
];

/// Every unit of the manifest, in the manifest's order. The compose-only units read no setting.
// @spec MOD-MAN-002, MOD-MAN-015, MOD-MAN-016, MOD-MAN-017
pub const UNIT_SETTINGS: &[UnitSettings] = &[
    unit(
        "chat",
        &["chat", "viewer_text", "cohost", "logging"],
        &[
            "chat.twitch.client_id",
            "chat.twitch.client_secret",
            "chat.twitch.access_token",
            "chat.twitch.refresh_token",
            "chat.youtube.api_key",
        ],
        &[],
        true,
    ),
    unit(
        "salience",
        &[
            "brain.salience",
            "brain.cortex",
            "brain.working_memory_events",
            "brain.working_memory_own_lines",
            "brain.input_limits",
            "viewer_text",
            "cohost",
            "llm",
            "tools",
            "logging",
        ],
        LLM_SECRETS,
        &[],
        false,
    ),
    unit(
        "affect",
        &[
            "brain.affect",
            "brain.input_limits",
            "viewer_text",
            "cohost",
            "llm",
            "logging",
        ],
        LLM_SECRETS,
        &[],
        false,
    ),
    unit(
        "memory",
        &[
            "brain.memory",
            "brain.input_limits",
            "viewer_text",
            "cohost",
            "llm",
            "logging",
        ],
        LLM_SECRETS,
        &["personality"],
        false,
    ),
    unit(
        "cortex",
        &[
            "brain.cortex",
            "brain.memory",
            "brain.salience",
            "brain.working_memory_events",
            "brain.working_memory_own_lines",
            "brain.input_limits",
            "viewer_text",
            "cohost",
            "llm",
            "tools",
            "logging",
        ],
        LLM_SECRETS,
        &["personality"],
        false,
    ),
    unit(
        "tools",
        &[
            "tools",
            "cohost",
            "chat",
            "viewer_text",
            "brain.input_limits",
            "network",
            "logging",
        ],
        &[
            "tools.servers.*.token",
            "chat.twitch.client_id",
            "chat.twitch.client_secret",
            "chat.youtube.api_key",
        ],
        &[],
        false,
    ),
    unit(
        "voice",
        &["voice", "network", "logging"],
        &["voice.openai.api_key"],
        &[],
        false,
    ),
    unit(
        "avatar",
        &["avatar", "logging"],
        &[],
        &["expressions"],
        true,
    ),
    unit(
        "eyes",
        &["vision", "llm", "network", "logging"],
        EYES_SECRETS,
        &[],
        false,
    ),
    unit(
        "ears",
        &["ears", "network", "logging"],
        &[
            "ears.openai.api_key",
            "ears.nemotron.api_key",
            "ears.kyutai.api_key",
        ],
        &[],
        false,
    ),
    unit("mouth", &["mouth", "logging"], &[], &[], false),
    unit(
        "connector-discord",
        &["connections", "logging"],
        &["connections.discord.token"],
        &[],
        false,
    ),
    unit("redis", &[], &[], &[], false),
    unit("postgres", &[], &[], &[], false),
    unit("ollama", &[], &[], &[], false),
    unit("tts", &[], &[], &[], false),
    unit("stt", &[], &[], &[], false),
    unit("tts-pocket", &[], &[], &[], false),
    unit("stt-nemotron", &[], &[], &[], false),
    unit("stt-kyutai", &[], &[], &[], false),
];

/// The ids of the units whose `config` declares the section, in manifest order (STORE-TASK-002).
// @spec STORE-TASK-002
pub fn units_reading_section(section: &str) -> Vec<&'static str> {
    UNIT_SETTINGS
        .iter()
        .filter(|u| u.config.contains(&section))
        .map(|u| u.id)
        .collect()
}

/// The declarations as JSON, the form the facade reads them in.
pub fn unit_settings_json() -> Value {
    Value::Array(
        UNIT_SETTINGS
            .iter()
            .map(|u| json!({"id": u.id, "composeName": u.compose_name, "config": u.config, "secrets": u.secrets, "documents": u.documents, "stateKey": u.state_key}))
            .collect(),
    )
}
