//! The optional services and the one Compose argv builder (CTRL-STACK-025 to 037). Ported from `compose-builder.test.ts`.
mod common;
use cohost_control::compose::{
    COMPOSE_PROFILES, ComposeBuilder, ComposeBuilderOptions, ComposeCommand, DockerSetting, Gpu,
    GpuState, OPTIONAL_SERVICES, STACK_DEFAULTS, StackRead, StackReader, StackSettings, StartOpts,
    StartPlan, addresses_compose_service, derive_optional_services, start_plan,
};
use common::{FakeExec, config};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn read(extra: &str, credentials: &[&str]) -> StackRead {
    StackRead {
        config: config(extra),
        credentials: credentials.iter().map(|s| s.to_string()).collect(),
    }
}
fn on(r: &StackRead) -> Vec<&'static str> {
    derive_optional_services(r)
        .into_iter()
        .filter(|d| d.on)
        .map(|d| d.service)
        .collect()
}
fn reason(r: &StackRead, service: &str) -> Option<String> {
    derive_optional_services(r)
        .into_iter()
        .find(|d| d.service == service)
        .unwrap()
        .reason
}

const DISCORD_ON: &str =
    "connections: { discord: { enabled: true, guild_id: \"1\", voice_channel_id: \"2\" } }\n";
const TOKEN: &[&str] = &["connections.discord.token"];

// ---- the derivation

// @spec CTRL-STACK-025
#[test]
fn the_derivation_covers_the_seven_optional_services_in_order_with_their_profiles() {
    let got: Vec<_> = OPTIONAL_SERVICES
        .iter()
        .map(|s| (s.service, s.profile))
        .collect();
    assert_eq!(
        got,
        [
            ("eyes", "eyes"),
            ("ears", "ears"),
            ("mouth", "mouth"),
            ("connector-discord", "discord"),
            ("tts-pocket", "pocket"),
            ("stt-nemotron", "nemotron"),
            ("stt-kyutai", "kyutai")
        ]
    );
    let d = derive_optional_services(&read("", &[]));
    assert_eq!(
        d.iter().map(|x| x.service).collect::<Vec<_>>(),
        OPTIONAL_SERVICES
            .iter()
            .map(|s| s.service)
            .collect::<Vec<_>>()
    );
    for x in &d {
        assert_eq!(x.on, x.reason.is_none(), "{}", x.service);
        assert!(x.on || !x.reason.as_deref().unwrap().is_empty());
    }
}

// @spec CTRL-STACK-025
#[test]
fn the_derivation_is_a_pure_function_of_the_read() {
    let r = read(DISCORD_ON, TOKEN);
    let before = derive_optional_services(&r);
    unsafe {
        std::env::set_var("COMPOSE_PROFILES", "eyes,ears");
        std::env::set_var("VISION_ENABLED", "true");
    }
    assert_eq!(derive_optional_services(&r), before);
    unsafe {
        std::env::remove_var("COMPOSE_PROFILES");
        std::env::remove_var("VISION_ENABLED");
    }
}

// @spec CTRL-STACK-026
#[test]
fn connector_discord_needs_enabled_a_token_and_both_ids() {
    assert!(on(&read(DISCORD_ON, TOKEN)).contains(&"connector-discord"));
    assert_eq!(reason(&read("connections: { discord: { enabled: false, guild_id: \"\", voice_channel_id: \"\" } }\n", &[]), "connector-discord").as_deref(), Some("connections.discord.enabled is false"));
    assert_eq!(
        reason(&read(DISCORD_ON, &[]), "connector-discord").as_deref(),
        Some("connections.discord.token is not set")
    );
    assert_eq!(
        reason(
            &read(
                "connections: { discord: { guild_id: \"\", voice_channel_id: \"2\" } }\n",
                TOKEN
            ),
            "connector-discord"
        )
        .as_deref(),
        Some("connections.discord.guild_id is empty")
    );
    assert_eq!(
        reason(
            &read("connections: { discord: { guild_id: \"1\" } }\n", TOKEN),
            "connector-discord"
        )
        .as_deref(),
        Some("connections.discord.voice_channel_id is empty")
    );
}

// @spec CTRL-STACK-027
#[test]
fn ears_needs_one_effective_source_with_its_need_met() {
    assert!(on(&read("ears: { sources: [http] }\n", &[])).contains(&"ears"));
    assert!(
        on(&read("ears: { sources: [desktop] }\n", &[])).contains(&"ears"),
        "a connector outside Compose"
    );
    assert!(
        on(&read(
            "ears: { sources: [dir], dir: { path: clips } }\n",
            &[]
        ))
        .contains(&"ears")
    );
    assert!(!on(&read("ears: { sources: [dir] }\n", &[])).contains(&"ears"));
    assert!(
        on(&read(DISCORD_ON, TOKEN)).contains(&"ears"),
        "unset sources are [discord]"
    );
    assert!(!on(&read(DISCORD_ON, &[])).contains(&"ears"));
    assert_eq!(
        reason(&read("ears: { sources: [] }\n", &[]), "ears").as_deref(),
        Some("ears.sources is empty")
    );
    let r = reason(&read("ears: { sources: [dir, discord] }\n", &[]), "ears").unwrap();
    assert!(r.contains("dir: ears.dir.path is empty"), "{r}");
    assert!(
        r.contains("discord: connections.discord.enabled is false")
            || r.contains("discord: connections.discord.token is not set"),
        "{r}"
    );
    assert!(
        r.contains("; "),
        "the unmet needs join with a semicolon: {r}"
    );
}

// @spec CTRL-STACK-027
#[test]
fn a_repeated_source_counts_once() {
    assert!(on(&read("ears: { sources: [http, http] }\n", &[])).contains(&"ears"));
}

// @spec CTRL-STACK-028
#[test]
fn mouth_needs_one_enabled_output_with_its_need_met() {
    assert!(
        on(&read(DISCORD_ON, TOKEN)).contains(&"mouth"),
        "the discord output is enabled by default"
    );
    assert!(!on(&read(DISCORD_ON, &[])).contains(&"mouth"));
    assert!(
        on(&read(
            "mouth: { outputs: { discord: { enabled: false }, dryrun: { enabled: true } } }\n",
            &[]
        ))
        .contains(&"mouth")
    );
    assert!(
        on(&read(
            "mouth: { outputs: { discord: { enabled: false }, file: { enabled: true } } }\n",
            &[]
        ))
        .contains(&"mouth")
    );
    assert!(on(&read("mouth: { outputs: { discord: { enabled: false }, http: { enabled: true, url: \"http://x:1/\" } } }\n", &[])).contains(&"mouth"));
    assert_eq!(
        reason(
            &read("mouth: { outputs: { discord: { enabled: false } } }\n", &[]),
            "mouth"
        )
        .as_deref(),
        Some("no mouth output is enabled")
    );
    let r = reason(
        &read("mouth: { outputs: { http: { enabled: true } } }\n", &[]),
        "mouth",
    )
    .unwrap();
    assert!(r.contains("http: mouth.outputs.http.url is empty"), "{r}");
    assert!(
        r.contains("discord: connections.discord.token is not set")
            || r.contains("discord: connections.discord.enabled is false"),
        "{r}"
    );
}

// @spec CTRL-STACK-029
#[test]
fn eyes_is_on_exactly_when_vision_is_enabled() {
    assert!(on(&read("vision: { enabled: true, model: v, obs: {} }\n", &[])).contains(&"eyes"));
    assert_eq!(
        reason(&read("", &[]), "eyes").as_deref(),
        Some("vision.enabled is false")
    );
}

// @spec CTRL-STACK-030
#[test]
fn the_pocket_server_needs_its_engine_and_a_url_that_addresses_the_compose_service() {
    let pocket = |url: &str, engine: &str| {
        read(
            &format!("voice: {{ engine: {engine}, pocket: {{ url: \"{url}\" }} }}\n"),
            &[],
        )
    };
    for url in [
        "http://tts-pocket:8000",
        "http://TTS-Pocket:8000/",
        "http://tts-pocket:8000/v1/speak",
    ] {
        assert!(on(&pocket(url, "pocket")).contains(&"tts-pocket"), "{url}");
    }
    assert_eq!(
        reason(&pocket("", "pocket"), "tts-pocket").as_deref(),
        Some("voice.pocket.url is blank")
    );
    for url in [
        "http://tts-pocket",
        "http://otherhost:8000",
        "https://tts-pocket:8000",
        "http://tts-pocket:9000",
    ] {
        assert!(
            reason(&pocket(url, "pocket"), "tts-pocket")
                .unwrap()
                .contains("outside Compose"),
            "{url}"
        );
    }
    assert!(
        reason(&pocket("http://tts-pocket:8000", "kokoro"), "tts-pocket")
            .unwrap()
            .contains("voice.engine")
    );
}

// @spec CTRL-STACK-030
#[test]
fn an_stt_server_needs_ears_on_its_engine_and_its_url() {
    let stt = |engine: &str, extra: &str| {
        read(
            &format!("ears: {{ sources: [http], stt_engine: {engine}{extra} }}\n"),
            &[],
        )
    };
    let servers = |r: &StackRead| {
        on(r)
            .into_iter()
            .filter(|s| s.starts_with("stt-"))
            .collect::<Vec<_>>()
    };
    assert_eq!(servers(&stt("nemotron", "")), ["stt-nemotron"]);
    assert_eq!(servers(&stt("kyutai", "")), ["stt-kyutai"]);
    assert!(
        reason(&stt("speaches", ""), "stt-nemotron")
            .unwrap()
            .contains("ears.stt_engine")
    );
    assert_eq!(
        reason(&stt("kyutai", ", kyutai: { url: \"\" }"), "stt-kyutai").as_deref(),
        Some("ears.kyutai.url is blank")
    );
    assert!(
        reason(
            &stt("nemotron", ", nemotron: { url: \"http://gpu-box:8080\" }"),
            "stt-nemotron"
        )
        .unwrap()
        .contains("outside Compose")
    );
    let off = read("ears: { sources: [], stt_engine: nemotron }\n", &[]);
    assert!(
        !on(&off).contains(&"stt-nemotron"),
        "ears off: no STT server"
    );
    assert!(
        reason(&off, "stt-nemotron")
            .unwrap()
            .contains("ears.stt_engine")
    );
}

// @spec CTRL-STACK-030
#[test]
fn a_url_addresses_a_compose_service_by_host_port_and_scheme() {
    assert!(addresses_compose_service(
        "http://tts-pocket:8000",
        "tts-pocket",
        8000
    ));
    assert!(
        addresses_compose_service("http://x/", "x", 80),
        "the default port is 80"
    );
    assert!(!addresses_compose_service("not a url", "x", 80));
    assert!(!addresses_compose_service("ftp://x:80", "x", 80));
}

// ---- the builder

#[derive(Clone)]
struct Reader(Arc<Mutex<Result<Option<StackSettings>, String>>>);

impl StackReader for Reader {
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        self.0.lock().unwrap().clone()
    }
}

fn off() -> StackSettings {
    StackSettings {
        gpu: Gpu::Off,
        ..STACK_DEFAULTS
    }
}

type OnPath = Arc<dyn Fn(&str) -> bool + Send + Sync>;

struct H {
    b: ComposeBuilder<FakeExec, Reader>,
    exec: FakeExec,
    reader: Reader,
    root: tempfile::TempDir,
}

struct HOpts {
    settings: Option<StackSettings>,
    runtimes: &'static str,
    nvidia_smi: bool,
    on_path: OnPath,
    env: Vec<(&'static str, &'static str)>,
}

impl Default for HOpts {
    fn default() -> Self {
        Self {
            settings: Some(off()),
            runtimes: "{\"runc\":{}}",
            nvidia_smi: false,
            on_path: Arc::new(|n| n == "docker" || n.starts_with("nvidia-smi")),
            env: vec![("BASE", "1")],
        }
    }
}

fn harness(o: HOpts) -> H {
    let exec = FakeExec::new(o.runtimes, o.nvidia_smi);
    let reader = Reader(Arc::new(Mutex::new(Ok(o.settings))));
    let root = tempfile::tempdir().unwrap();
    let b = build(&exec, &reader, root.path().to_path_buf(), o.env, o.on_path);
    H {
        b,
        exec,
        reader,
        root,
    }
}

fn build(
    exec: &FakeExec,
    reader: &Reader,
    cwd: PathBuf,
    env: Vec<(&str, &str)>,
    on_path: OnPath,
) -> ComposeBuilder<FakeExec, Reader> {
    ComposeBuilder::new(ComposeBuilderOptions {
        exec: exec.clone(),
        data_dir: cwd.join("data"),
        version: "0.0.0-test".into(),
        files: common::shipped(&cwd),
        env: env
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        on_path: Some(Box::new(move |n, _| on_path(n))),
        observe: reader.clone(),
        gpu: Some(GpuState::default()),
    })
}

fn all_profiles() -> Vec<String> {
    COMPOSE_PROFILES
        .iter()
        .flat_map(|p| ["--profile".to_string(), p.to_string()])
        .collect()
}
fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}
fn ok(c: Result<ComposeCommand, String>) -> ComposeCommand {
    c.unwrap_or_else(|e| panic!("refused: {e}"))
}
/// `pairs` with the data folder and the version every command carries.
fn with_data(h: &H, pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut m = env(pairs);
    m.insert(
        "COHOST_DATA_DIR".into(),
        h.root.path().join("data").display().to_string(),
    );
    m.insert("COHOST_VERSION".into(), "0.0.0-test".into());
    m
}

fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

// @spec CTRL-STACK-031, CTRL-STACK-032
#[tokio::test]
async fn observe_scope_is_the_executable_compose_the_base_file_every_profile_then_the_command() {
    let h = harness(HOpts::default());
    let c = ok(h.b.observe(&["ps", "--all", "--format", "json"]).await);
    assert_eq!(c.bin, "docker");
    let mut want = s(&["compose", "-f", "docker-compose.yml"]);
    want.extend(all_profiles());
    want.extend(s(&["ps", "--all", "--format", "json"]));
    assert_eq!(c.args, want);
    assert!(!c.args.contains(&"--env-file".to_string()) && !c.args.contains(&"-p".to_string()));
}

// @spec CTRL-STACK-032
#[tokio::test]
async fn start_scope_adds_the_profiles_derived_on_and_the_named_services_own() {
    let h = harness(HOpts::default());
    let mut plan = start_plan(&StackRead {
        config: config("vision: { enabled: true, model: v, obs: {} }\nears: { sources: [http] }\n"),
        credentials: vec![],
    });
    plan.stack = off();
    let up = ok(h.b.start(&plan, &["up", "-d"], StartOpts::default()).await);
    assert_eq!(
        up.args,
        s(&[
            "compose",
            "-f",
            "docker-compose.yml",
            "--profile",
            "eyes",
            "--profile",
            "ears",
            "up",
            "-d"
        ])
    );
    let named = ok(h
        .b
        .start(
            &plan,
            &["up", "-d", "connector-discord"],
            StartOpts {
                named: Some("connector-discord"),
                ..Default::default()
            },
        )
        .await);
    assert_eq!(
        named.args,
        s(&[
            "compose",
            "-f",
            "docker-compose.yml",
            "--profile",
            "eyes",
            "--profile",
            "ears",
            "--profile",
            "discord",
            "up",
            "-d",
            "connector-discord"
        ])
    );
    let already = ok(h
        .b
        .start(
            &plan,
            &["up", "-d", "eyes"],
            StartOpts {
                named: Some("eyes"),
                ..Default::default()
            },
        )
        .await);
    assert_eq!(
        already.args.iter().filter(|a| *a == "eyes").count(),
        2,
        "eyes's profile once, then the service"
    );
    let job = ok(h
        .b
        .start(
            &plan,
            &["run", "-d", "--rm", "--name", "n", "consolidate"],
            StartOpts {
                named: Some("consolidate"),
                ..Default::default()
            },
        )
        .await);
    assert!(job.args.join(" ").contains("--profile maintenance run"));
    let redis = ok(h
        .b
        .start(
            &plan,
            &["up", "-d", "redis"],
            StartOpts {
                named: Some("redis"),
                ..Default::default()
            },
        )
        .await);
    assert_eq!(
        redis.args[3..redis.args.len() - 3],
        s(&["--profile", "eyes", "--profile", "ears"]),
        "an unprofiled service adds no profile"
    );
}

// @spec CTRL-STACK-053
#[tokio::test]
async fn no_command_carries_a_project_flag_or_a_project_name() {
    let h = harness(HOpts {
        env: vec![("BASE", "1"), ("COMPOSE_PROJECT_NAME", "anatomy-lab")],
        ..Default::default()
    });
    let plan = StartPlan {
        stack: off(),
        ..start_plan(&read("", &[]))
    };
    let commands = vec![
        ok(h.b.observe(&["ps", "--all", "--format", "json"]).await),
        ok(h.b.observe(&["stop", "cortex"]).await),
        ok(h.b
            .start(
                &plan,
                &["up", "-d", "cortex"],
                StartOpts {
                    named: Some("cortex"),
                    ..Default::default()
                },
            )
            .await),
        ok(h.b
            .start(
                &plan,
                &["up", "-d", "--remove-orphans"],
                StartOpts::default(),
            )
            .await),
    ];
    for c in commands {
        assert!(
            !c.args.iter().any(|a| a == "-p"
                || a.starts_with("--project-name")
                || a.starts_with("--project-directory")),
            "{:?}",
            c.args
        );
        assert!(!c.env.contains_key("COMPOSE_PROJECT_NAME"));
    }
}

// @spec CTRL-STACK-031, CTRL-STACK-036, CTRL-RUNTIME-013
#[tokio::test]
async fn the_environment_keeps_the_base_drops_compose_variables_and_sets_the_isolation_and_images()
{
    let ambient = vec![
        ("BASE", "1"),
        ("COMPOSE_FILE", "x.yml"),
        ("COMPOSE_PROFILES", "eyes"),
        ("COMPOSE_PROJECT_NAME", "p"),
        ("COMPOSE_PATH_SEPARATOR", ";"),
        ("COHOST_ISOLATION", "{\"LLM_PROVIDER\":\"mock\"}"),
        ("KOKORO_IMAGE", "evil:1"),
        ("SPEACHES_IMAGE", "evil:2"),
    ];
    let h = harness(HOpts {
        env: ambient,
        ..Default::default()
    });
    let o = ok(h.b.observe(&["stop"]).await);
    assert_eq!(
        o.env,
        with_data(
            &h,
            &[
                ("BASE", "1"),
                ("COHOST_ISOLATION", ""),
                ("KOKORO_IMAGE", ""),
                ("SPEACHES_IMAGE", "")
            ]
        )
    );
    let mut stack = off();
    stack.images.kokoro = "ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126".into();
    let plan = StartPlan {
        stack,
        ..start_plan(&read("", &[]))
    };
    let isolation = vec![("LLM_PROVIDER".to_string(), "mock".to_string())];
    let st = ok(h
        .b
        .start(
            &plan,
            &["up", "-d", "cortex"],
            StartOpts {
                named: Some("cortex"),
                isolation: Some(&isolation),
            },
        )
        .await);
    assert_eq!(
        st.env,
        with_data(
            &h,
            &[
                ("BASE", "1"),
                ("COHOST_ISOLATION", "{\"LLM_PROVIDER\":\"mock\"}"),
                (
                    "KOKORO_IMAGE",
                    "ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126"
                ),
                ("SPEACHES_IMAGE", "")
            ]
        )
    );
}

// @spec CTRL-STACK-031
#[tokio::test]
async fn an_isolation_preset_that_names_no_override_refuses_the_command() {
    let h = harness(HOpts::default());
    let plan = StartPlan {
        stack: off(),
        ..start_plan(&read("", &[]))
    };
    let isolation = vec![("NOT_AN_OVERRIDE".to_string(), "x".to_string())];
    let r =
        h.b.start(
            &plan,
            &["up", "-d"],
            StartOpts {
                isolation: Some(&isolation),
                ..Default::default()
            },
        )
        .await;
    assert!(r.unwrap_err().contains("NOT_AN_OVERRIDE"));
}

// @spec CTRL-RUNTIME-012, CTRL-STACK-036
#[tokio::test]
async fn for_docker_exe_wslenv_lists_the_forwarded_names_once_and_keeps_other_entries() {
    let h = harness(HOpts {
        settings: Some(StackSettings {
            docker_bin: DockerSetting::DockerExe,
            ..off()
        }),
        on_path: Arc::new(|n| n == "docker.exe"),
        env: vec![
            ("WSLENV", "FOO/u:COHOST_ISOLATION:COMPOSE_FILE/p"),
            ("COMPOSE_FILE", "a"),
        ],
        ..Default::default()
    });
    let c = ok(h.b.observe(&["ps"]).await);
    assert_eq!(c.bin, "docker.exe");
    assert_eq!(
        c.env["WSLENV"],
        "FOO/u:COHOST_ISOLATION:KOKORO_IMAGE:SPEACHES_IMAGE:COHOST_DATA_DIR/p:COHOST_VERSION",
        "the data folder is a path, translated for Windows"
    );
    let inherited = harness(HOpts {
        settings: Some(StackSettings {
            docker_bin: DockerSetting::DockerExe,
            ..off()
        }),
        on_path: Arc::new(|n| n == "docker.exe"),
        env: vec![("WSLENV", "COHOST_DATA_DIR:BAR/l")],
        ..Default::default()
    });
    assert_eq!(
        ok(inherited.b.observe(&["ps"]).await).env["WSLENV"],
        "BAR/l:COHOST_ISOLATION:KOKORO_IMAGE:SPEACHES_IMAGE:COHOST_DATA_DIR/p:COHOST_VERSION",
        "an inherited entry of the data folder without /p is replaced by one with it"
    );
    let linux = harness(HOpts {
        env: vec![("WSLENV", "FOO")],
        ..Default::default()
    });
    assert_eq!(
        ok(linux.b.observe(&["ps"]).await).env["WSLENV"],
        "FOO",
        "another executable: WSLENV untouched"
    );
}

// @spec CTRL-STACK-063
#[tokio::test]
async fn every_command_carries_the_data_folder_and_the_version_over_any_ambient_value() {
    let h = harness(HOpts {
        env: vec![
            ("COHOST_DATA_DIR", "/elsewhere"),
            ("COHOST_VERSION", "9.9.9"),
        ],
        ..Default::default()
    });
    let data = h.root.path().join("data").display().to_string();
    for c in [
        ok(h.b.observe(&["ps"]).await),
        ok(h.b
            .start(
                &start_plan(&read("", &[])),
                &["up", "-d"],
                StartOpts::default(),
            )
            .await),
    ] {
        assert_eq!(c.env["COHOST_DATA_DIR"], data);
        assert_eq!(c.env["COHOST_VERSION"], "0.0.0-test");
    }
}

// @spec CTRL-STACK-036
#[tokio::test]
async fn compose_entries_leave_wslenv_for_every_executable() {
    let h = harness(HOpts {
        env: vec![("WSLENV", "FOO/u:COMPOSE_FILE/p:BAR")],
        ..Default::default()
    });
    assert_eq!(ok(h.b.observe(&["ps"]).await).env["WSLENV"], "FOO/u:BAR");
    let only = harness(HOpts {
        env: vec![("WSLENV", "COMPOSE_FILE/p")],
        ..Default::default()
    });
    assert!(!ok(only.b.observe(&["ps"]).await).env.contains_key("WSLENV"));
}

// @spec CTRL-STACK-012
#[tokio::test]
async fn the_executable_follows_the_setting_and_a_missing_one_is_a_refusal() {
    let bin = |h: H| async move {
        let h = h;
        ok(h.b.observe(&["ps"]).await).bin
    };
    assert_eq!(
        bin(harness(HOpts {
            settings: Some(StackSettings {
                docker_bin: DockerSetting::DockerExe,
                ..off()
            }),
            on_path: Arc::new(|_| true),
            ..Default::default()
        }))
        .await,
        "docker.exe"
    );
    assert_eq!(
        bin(harness(HOpts {
            settings: Some(off()),
            on_path: Arc::new(|n| n == "docker.exe"),
            ..Default::default()
        }))
        .await,
        "docker.exe"
    );
    assert_eq!(
        bin(harness(HOpts {
            settings: None,
            on_path: Arc::new(|n| n == "docker" || n == "docker.exe"),
            ..Default::default()
        }))
        .await,
        "docker"
    );
    let none = harness(HOpts {
        on_path: Arc::new(|_| false),
        ..Default::default()
    })
    .b
    .observe(&["ps"])
    .await
    .unwrap_err();
    assert!(none.contains("docker.exe") && none.contains("stack.docker_bin"));
    let fixed = harness(HOpts {
        settings: Some(StackSettings {
            docker_bin: DockerSetting::DockerExe,
            ..off()
        }),
        on_path: Arc::new(|n| n == "docker"),
        ..Default::default()
    })
    .b
    .observe(&["ps"])
    .await
    .unwrap_err();
    assert!(fixed.contains("docker.exe") && fixed.contains("stack.docker_bin"));
}

fn has_gpu_file(c: &ComposeCommand) -> bool {
    c.args.iter().take(5).cloned().collect::<Vec<_>>().join(" ")
        == "compose -f docker-compose.yml -f docker-compose.gpu.yml"
}

// @spec CTRL-STACK-033
#[tokio::test]
async fn the_gpu_overlay_is_on_always_off_never_and_under_auto_follows_the_detection() {
    let gpu = |settings: StackSettings, runtimes: &'static str| async move {
        has_gpu_file(&ok(harness(HOpts {
            settings: Some(settings),
            runtimes,
            ..Default::default()
        })
        .b
        .observe(&["ps"])
        .await))
    };
    assert!(
        gpu(
            StackSettings {
                gpu: Gpu::On,
                ..STACK_DEFAULTS
            },
            "{}"
        )
        .await
    );
    assert!(
        !gpu(
            StackSettings {
                gpu: Gpu::Off,
                ..STACK_DEFAULTS
            },
            "{\"nvidia\":{}}"
        )
        .await
    );
    let found = harness(HOpts {
        settings: Some(STACK_DEFAULTS),
        runtimes: "{\"nvidia\":{\"path\":\"nvidia-container-runtime\"},\"runc\":{}}",
        ..Default::default()
    });
    assert!(has_gpu_file(&ok(found.b.observe(&["ps"]).await)));
    let calls = found.exec.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (
            calls[0].file.as_str(),
            calls[0].args.clone(),
            calls[0].timeout_ms
        ),
        (
            "docker",
            s(&["info", "--format", "{{json .Runtimes}}"]),
            Some(10_000)
        )
    );
    found.b.observe(&["ps"]).await.unwrap();
    assert_eq!(
        found.exec.calls().len(),
        1,
        "the process's last result is reused"
    );
    for runtimes in ["{\"runc\":{}}", "not json", "null", "[\"nvidia\"]"] {
        assert!(!gpu(STACK_DEFAULTS, runtimes).await, "{runtimes}");
    }
}

// @spec CTRL-STACK-033
#[tokio::test]
async fn nvidia_smi_counts_only_for_docker_exe_and_a_launch_detects_again() {
    let linux = harness(HOpts {
        settings: Some(STACK_DEFAULTS),
        nvidia_smi: true,
        ..Default::default()
    });
    assert!(!has_gpu_file(&ok(linux.b.observe(&["ps"]).await)));
    assert!(
        !linux
            .exec
            .calls()
            .iter()
            .any(|c| c.file.starts_with("nvidia-smi"))
    );
    let wsl = harness(HOpts {
        settings: Some(StackSettings {
            docker_bin: DockerSetting::DockerExe,
            ..STACK_DEFAULTS
        }),
        nvidia_smi: true,
        on_path: Arc::new(|n| n == "docker.exe" || n == "nvidia-smi.exe"),
        ..Default::default()
    });
    assert!(has_gpu_file(&ok(wsl.b.observe(&["ps"]).await)));
    let relaunch = harness(HOpts {
        settings: Some(STACK_DEFAULTS),
        ..Default::default()
    });
    relaunch.b.observe(&["ps"]).await.unwrap();
    relaunch.b.detect_gpu(&STACK_DEFAULTS).await;
    assert_eq!(
        relaunch
            .exec
            .calls()
            .iter()
            .filter(|c| c.args.first().map(String::as_str) == Some("info"))
            .count(),
        2,
        "a launch detects again"
    );
}

// @spec CTRL-STACK-033
#[tokio::test]
async fn the_detection_is_kept_per_executable_and_a_setting_other_than_auto_forgets_it() {
    let exec = FakeExec::new("{}", false);
    exec.per_bin
        .lock()
        .unwrap()
        .push(("docker".into(), "{\"nvidia\":{}}".into()));
    let reader = Reader(Arc::new(Mutex::new(Ok(Some(StackSettings {
        docker_bin: DockerSetting::Docker,
        ..STACK_DEFAULTS
    })))));
    let root = tempfile::tempdir().unwrap();
    let b = build(
        &exec,
        &reader,
        root.path().to_path_buf(),
        vec![],
        Arc::new(|n| n == "docker" || n == "docker.exe"),
    );
    let set = |v: StackSettings| *reader.0.lock().unwrap() = Ok(Some(v));
    let infos = || {
        exec.calls()
            .iter()
            .filter(|c| c.args.first().map(String::as_str) == Some("info"))
            .map(|c| c.file.clone())
            .collect::<Vec<_>>()
    };
    assert!(has_gpu_file(&ok(b.observe(&["ps"]).await)));
    set(StackSettings {
        docker_bin: DockerSetting::DockerExe,
        ..STACK_DEFAULTS
    });
    assert!(
        !has_gpu_file(&ok(b.observe(&["ps"]).await)),
        "docker.exe is detected on its own"
    );
    assert_eq!(infos(), ["docker", "docker.exe"]);
    set(StackSettings {
        gpu: Gpu::Off,
        docker_bin: DockerSetting::Docker,
        ..STACK_DEFAULTS
    });
    b.observe(&["ps"]).await.unwrap();
    set(StackSettings {
        docker_bin: DockerSetting::Docker,
        ..STACK_DEFAULTS
    });
    assert!(has_gpu_file(&ok(b.observe(&["ps"]).await)));
    assert_eq!(
        infos(),
        ["docker", "docker.exe", "docker"],
        "back to auto: detected again"
    );
}

// @spec CTRL-STACK-035
#[tokio::test]
async fn an_unusable_store_gives_every_stack_default_to_an_observe_command() {
    let h = harness(HOpts {
        settings: None,
        runtimes: "{\"nvidia\":{}}",
        ..Default::default()
    });
    let c = ok(h.b.observe(&["stop"]).await);
    let mut want = s(&[
        "compose",
        "-f",
        "docker-compose.yml",
        "-f",
        "docker-compose.gpu.yml",
    ]);
    want.extend(all_profiles());
    want.push("stop".into());
    assert_eq!(c.args, want);
    assert_eq!(c.env["KOKORO_IMAGE"], "");
    assert_eq!(h.exec.calls()[0].args[0], "info");
}

// @spec CTRL-STACK-035
#[tokio::test]
async fn a_read_that_fails_for_another_reason_fails_the_command_with_its_message() {
    let h = harness(HOpts::default());
    *h.reader.0.lock().unwrap() = Err("database is locked\nmore".into());
    let e = h.b.observe(&["ps"]).await.unwrap_err();
    assert_eq!(
        e,
        "the settings store cannot be read for the stack settings: database is locked"
    );
    *h.reader.0.lock().unwrap() = Err("x".repeat(900));
    assert_eq!(h.b.observe(&["ps"]).await.unwrap_err().len(), 500);
}

// @spec CTRL-STACK-037
#[tokio::test]
async fn a_dot_env_in_the_runtime_copy_refuses_every_command_and_is_never_read() {
    type Make = fn(&std::path::Path);
    let makes: [Make; 3] = [
        |p| std::fs::write(p, "SECRET=hunter2\n").unwrap(),
        |p| std::fs::create_dir(p).unwrap(),
        |p| std::os::unix::fs::symlink(p.parent().unwrap().join("nowhere"), p).unwrap(),
    ];
    for make in makes {
        let h = harness(HOpts::default());
        let runtime = common::runtime_of(&h.root.path().join("data"));
        std::fs::create_dir_all(&runtime).unwrap();
        let path = runtime.join(".env");
        make(&path);
        let want = format!(
            "{} exists: cohost reads no .env and Compose would apply it; delete it",
            path.display()
        );
        assert_eq!(h.b.observe(&["ps"]).await.unwrap_err(), want);
        assert_eq!(
            h.b.start(
                &start_plan(&read("", &[])),
                &["up", "-d"],
                StartOpts::default()
            )
            .await
            .unwrap_err(),
            want
        );
        assert!(h.exec.calls().is_empty(), "nothing ran");
        assert!(
            !runtime.join("docker-compose.yml").exists(),
            "the refusal comes before the copy is written"
        );
    }
}

// @spec CTRL-STACK-037
#[tokio::test]
async fn a_dot_env_that_cannot_be_inspected_refuses_the_command_and_names_the_error() {
    use std::os::unix::fs::PermissionsExt;
    let h = harness(HOpts::default());
    let probe = h.root.path().join("probe");
    std::fs::write(&probe, "").unwrap();
    if std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&probe).unwrap()) == 0 {
        eprintln!("skipped: root reads any directory");
        return;
    }
    let dir = common::runtime_of(&h.root.path().join("data"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o600)).unwrap();
    let e = h.b.observe(&["ps"]).await.unwrap_err();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        e,
        format!(
            "{} cannot be inspected (EACCES): cohost reads no .env and Compose would apply one; make it readable or delete it",
            dir.join(".env").display()
        )
    );
}

// @spec CTRL-STACK-032
#[test]
fn the_profile_list_is_the_compose_files_and_no_file_defines_one_outside_it() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in ["docker-compose.yml", "docker-compose.gpu.yml"] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        let doc = cohost_config::yaml::parse_yaml(&text).unwrap();
        for (name, svc) in doc["services"].as_object().into_iter().flatten() {
            for p in svc["profiles"].as_array().into_iter().flatten() {
                assert!(
                    COMPOSE_PROFILES.contains(&p.as_str().unwrap()),
                    "{file}: {name} has profile {p}"
                );
            }
        }
    }
    assert_eq!(
        COMPOSE_PROFILES,
        [
            "eyes",
            "ears",
            "mouth",
            "discord",
            "pocket",
            "nemotron",
            "kyutai",
            "maintenance"
        ]
    );
}

// @spec CTRL-STACK-053
#[test]
fn the_compose_file_names_the_project_cohost() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let doc = cohost_config::yaml::parse_yaml(
        &std::fs::read_to_string(root.join("docker-compose.yml")).unwrap(),
    )
    .unwrap();
    assert_eq!(doc["name"], "cohost");
}

// @spec CTRL-STACK-030
#[test]
fn a_url_that_is_only_javascript_whitespace_is_blank() {
    // The schema refuses such a value, so the read is built by hand: the derivation must not depend on the schema's having run.
    let pocket = |url: &str| {
        let mut r = read("", &[]);
        r.config["voice"]["engine"] = "pocket".into();
        r.config["voice"]["pocket"]["url"] = url.into();
        r
    };
    assert_eq!(
        reason(&pocket("   "), "tts-pocket").as_deref(),
        Some("voice.pocket.url is blank")
    );
    assert_eq!(
        reason(&pocket("\u{FEFF}"), "tts-pocket").as_deref(),
        Some("voice.pocket.url is blank"),
        "JavaScript trims U+FEFF"
    );
    assert!(
        reason(&pocket("\u{85}"), "tts-pocket")
            .unwrap()
            .contains("outside Compose"),
        "JavaScript does not trim U+0085"
    );
}

// @spec CTRL-RUNTIME-012
#[test]
fn a_non_ascii_executable_name_does_not_panic() {
    let base = BTreeMap::from([("WSLENV".to_string(), "A".to_string())]);
    for bin in ["éabc", "é", "docker.exé", "docker.EXE"] {
        let _ = cohost_control::compose::compose_env(bin, &base, &[("X", "1".to_string())]);
    }
    let env = cohost_control::compose::compose_env("docker.EXE", &base, &[("X", "1".to_string())]);
    assert_eq!(
        env["WSLENV"], "A:X",
        "the suffix is matched without regard to case"
    );
}

// @spec CTRL-STACK-035
#[tokio::test]
async fn the_read_failure_text_is_cut_in_utf16_units_and_keeps_a_carriage_return() {
    let h = harness(HOpts::default());
    *h.reader.0.lock().unwrap() = Err("busy\r\nmore".into());
    assert_eq!(
        h.b.observe(&["ps"]).await.unwrap_err(),
        "the settings store cannot be read for the stack settings: busy\r"
    );
    *h.reader.0.lock().unwrap() = Err("😀".repeat(400));
    let e = h.b.observe(&["ps"]).await.unwrap_err();
    assert_eq!(
        e.encode_utf16().count(),
        500,
        "500 UTF-16 units, as JavaScript counts them"
    );
}

// @spec CTRL-STACK-037
#[tokio::test]
async fn a_dot_env_that_fails_to_inspect_names_its_errno() {
    let h = harness(HOpts::default());
    let runtime = common::runtime_of(&h.root.path().join("data"));
    std::fs::create_dir_all(runtime.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("0.0.0-test", &runtime).unwrap();
    let e = h.b.observe(&["ps"]).await.unwrap_err();
    assert!(e.contains("cannot be inspected (ELOOP)"), "{e}");
}
