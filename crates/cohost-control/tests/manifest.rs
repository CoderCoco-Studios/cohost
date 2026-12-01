//! The service manifest: the allow-list of controllable units (CTRL-MANIFEST-*). Ported from `packages/control/test/manifest*.test.ts`.
use cohost_config::units::UNIT_SETTINGS;
use cohost_control::manifest::{
    StartMode, app_service_ids, find_service, service_manifest, unit_descriptors,
};

fn ids() -> Vec<&'static str> {
    service_manifest().iter().map(|s| s.id).collect()
}

// @spec CTRL-MANIFEST-001
#[test]
fn the_manifest_lists_exactly_twenty_units_in_order() {
    assert_eq!(
        ids(),
        [
            "chat",
            "salience",
            "affect",
            "memory",
            "cortex",
            "tools",
            "voice",
            "avatar",
            "eyes",
            "ears",
            "mouth",
            "connector-discord",
            "redis",
            "postgres",
            "ollama",
            "tts",
            "stt",
            "tts-pocket",
            "stt-nemotron",
            "stt-kyutai"
        ]
    );
}

// @spec CTRL-MANIFEST-001
#[test]
fn the_dashboard_is_not_a_unit() {
    assert!(find_service("dashboard").is_none());
}

// @spec CTRL-MANIFEST-002
#[test]
fn groups_and_default_modes() {
    for s in service_manifest() {
        let expected: &[&str] = match s.id {
            "memory" => &["memory", "memory-recall", "memory-notes"],
            "chat" | "salience" | "affect" | "cortex" | "tools" | "voice" | "avatar" | "eyes"
            | "ears" | "mouth" | "connector-discord" => &[s.id],
            _ => &[],
        };
        assert_eq!(s.groups, expected, "{}", s.id);
        let fresh = !s.groups.is_empty() && s.id != "memory";
        assert_eq!(
            s.default_mode,
            if fresh {
                StartMode::Fresh
            } else {
                StartMode::Resume
            },
            "{}",
            s.id
        );
    }
}

// @spec CTRL-MANIFEST-003
#[test]
fn only_redis_and_postgres_are_infra() {
    let infra: Vec<_> = service_manifest()
        .iter()
        .filter(|s| s.infra)
        .map(|s| s.id)
        .collect();
    assert_eq!(infra, ["redis", "postgres"]);
}

// @spec CTRL-MANIFEST-003
#[test]
fn the_isolation_presets_are_exactly_the_specified_ones() {
    let preset = |id: &str| find_service(id).unwrap().isolated_env.to_vec();
    assert_eq!(preset("chat"), [("CHAT_SOURCES", "[fake]")]);
    assert_eq!(
        preset("memory"),
        [("MEMORY_STORE", "memory"), ("MEMORY_EMBEDDER", "hash")]
    );
    assert_eq!(preset("cortex"), [("LLM_PROVIDER", "mock")]);
    assert_eq!(preset("tools"), [("TOOLS_MODE", "mock")]);
    assert_eq!(preset("voice"), [("VOICE_ENGINE", "stub")]);
    assert_eq!(preset("avatar"), [("AVATAR_DRIVER", "null")]);
    assert_eq!(
        preset("eyes"),
        [("VISION_ENABLED", "false"), ("VISION_PROVIDER", "stub")]
    );
    assert_eq!(
        preset("ears"),
        [("EARS_SOURCES", "[]"), ("EARS_STT_ENGINE", "stub")]
    );
    assert_eq!(
        preset("mouth"),
        [
            ("MOUTH_DISCORD_ENABLED", "false"),
            ("MOUTH_DRYRUN_ENABLED", "true")
        ]
    );
    assert_eq!(
        preset("connector-discord"),
        [("CONNECTIONS_DISCORD_ENABLED", "false")]
    );
    for id in [
        "salience",
        "affect",
        "redis",
        "postgres",
        "ollama",
        "tts",
        "stt",
        "tts-pocket",
        "stt-nemotron",
        "stt-kyutai",
    ] {
        assert!(preset(id).is_empty(), "{id}");
    }
}

// @spec CTRL-GUARD-008
#[test]
fn only_cortex_requires_other_units() {
    assert_eq!(
        find_service("cortex").unwrap().requires,
        ["salience", "affect"]
    );
    for s in service_manifest().iter().filter(|s| s.id != "cortex") {
        assert!(s.requires.is_empty(), "{}", s.id);
    }
}

// @spec CTRL-MANIFEST-004
#[test]
fn an_id_that_is_not_an_entry_is_not_found() {
    for id in ["nope", "cortex; rm -rf /", "", "Cortex", "cortex "] {
        assert!(find_service(id).is_none(), "{id:?}");
    }
    assert_eq!(find_service("cortex").unwrap().compose_name, "cortex");
}

// @spec CTRL-MANIFEST-005
#[test]
fn the_application_ids_are_the_twelve_units_with_a_pnpm_filter() {
    assert_eq!(
        app_service_ids(),
        [
            "chat",
            "salience",
            "affect",
            "memory",
            "cortex",
            "tools",
            "voice",
            "avatar",
            "eyes",
            "ears",
            "mouth",
            "connector-discord"
        ]
    );
    assert_eq!(
        find_service("cortex").unwrap().pnpm_filter,
        Some("@cohost/cortex")
    );
    assert_eq!(find_service("redis").unwrap().pnpm_filter, None);
}

// @spec CTRL-MANIFEST-006
#[test]
fn the_engine_servers_are_compose_only_with_no_group_and_resume() {
    for id in ["tts-pocket", "stt-nemotron", "stt-kyutai"] {
        let s = find_service(id).unwrap();
        assert_eq!(s.pnpm_filter, None, "{id}");
        assert!(
            s.groups.is_empty() && s.isolated_env.is_empty() && !s.infra,
            "{id}"
        );
        assert_eq!(s.default_mode, StartMode::Resume, "{id}");
    }
}

// @spec MOD-MAN-002, MOD-MAN-015, MOD-MAN-016, MOD-MAN-017
#[test]
fn the_settings_declarations_come_from_the_config_crate_in_its_order() {
    assert_eq!(
        ids(),
        UNIT_SETTINGS.iter().map(|u| u.id).collect::<Vec<_>>()
    );
    for (s, u) in service_manifest().iter().zip(UNIT_SETTINGS) {
        assert_eq!(s.compose_name, u.compose_name);
        assert_eq!(s.config, u.config);
        assert_eq!(s.secrets, u.secrets);
        assert_eq!(s.documents, u.documents);
        assert_eq!(s.state_key, u.state_key);
    }
}

// @spec MOD-MAN-001, MOD-MAN-003, MOD-MAN-004, MOD-MAN-005
#[test]
fn the_module_contract_fields() {
    let pause: Vec<_> = service_manifest()
        .iter()
        .filter(|s| s.pause)
        .map(|s| s.id)
        .collect();
    assert_eq!(pause, ["salience", "affect", "cortex"]);
    assert_eq!(
        find_service("cortex").unwrap().uses,
        ["salience", "affect", "memory", "tools"]
    );
    assert_eq!(find_service("salience").unwrap().uses, ["affect", "cortex"]);
    assert_eq!(find_service("avatar").unwrap().uses, ["voice"]);
    assert_eq!(find_service("mouth").unwrap().uses, ["voice"]);
    assert_eq!(find_service("tools").unwrap().uses, ["memory"]);
    assert_eq!(find_service("chat").unwrap().test.inputs, ["text"]);
    assert_eq!(
        find_service("chat").unwrap().test.observe,
        ["chat.message", "inject.result"]
    );
    assert_eq!(
        find_service("voice").unwrap().test.observe,
        ["voice.utterance", "voice.playing", "voice.done"]
    );
    for s in service_manifest() {
        for u in s.requires {
            assert!(s.uses.contains(u), "{} requires {u} without using it", s.id);
        }
    }
    for id in ["tts-pocket", "stt-nemotron", "stt-kyutai"] {
        for s in service_manifest() {
            assert!(
                !s.uses.contains(&id) && !s.requires.contains(&id),
                "{} lists {id}",
                s.id
            );
        }
    }
}

// @spec CTRL-MANIFEST-001
#[test]
fn the_descriptors_carry_no_argv_material() {
    let d = unit_descriptors();
    let all = d.as_array().unwrap();
    assert_eq!(all.len(), 20);
    let cortex = all.iter().find(|u| u["id"] == "cortex").unwrap();
    assert_eq!(
        cortex["requires"],
        serde_json::json!(["salience", "affect"])
    );
    assert_eq!(cortex["defaultMode"], "fresh");
    assert_eq!(cortex["infra"], false);
    assert_eq!(cortex["pause"], true);
    assert_eq!(
        cortex["test"],
        serde_json::json!({"inputs": ["attention.focus"], "observe": ["brain.status", "brain.say"]})
    );
    let mut keys: Vec<_> = cortex.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "config",
            "defaultMode",
            "id",
            "infra",
            "pause",
            "requires",
            "test",
            "uses"
        ]
    );
    assert_eq!(all[0]["defaultMode"], "fresh");
    assert_eq!(
        all.iter().find(|u| u["id"] == "redis").unwrap()["infra"],
        true
    );
}
