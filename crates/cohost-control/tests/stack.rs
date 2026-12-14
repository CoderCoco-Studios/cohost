//! The stack controller's status probe, restart counts, stop-all and restart-all, and the stack state (CTRL-STACK-006 to 011, 014, 016).
//! Ported from `stack.test.ts` and the restart-count cases of `stack-rebuild.test.ts`.
mod common;
use cohost_control::compose::{
    ComposeBuilderOptions, Gpu, STACK_DEFAULTS, StackReader, StackSettings,
};
use cohost_control::controller::{
    ActionOptions, Audit, ControllerOptions, GroupResetter, LifecycleRecord, Runtime,
    RuntimeResult, ServiceController, StartOptions,
};
use cohost_control::provision::NoProvision;
use cohost_control::runtime::ComposeRuntimeOptions;
use cohost_control::stack::{
    ContainerStatus, DockerState, RunningAction, StackController, StackControllerOptions,
    StackStatus, semver_cmp, stack_state, stack_versions,
};
use common::{Run, ScriptExec, fail, out};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct NoGpu;
impl StackReader for NoGpu {
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        Ok(Some(StackSettings {
            gpu: Gpu::Off,
            ..STACK_DEFAULTS
        }))
    }
}

fn ps(rows: &[Value]) -> String {
    let full: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut o = json!({"Service": "x", "State": "running", "Health": "", "ExitCode": 0});
            for (k, v) in r.as_object().unwrap() {
                o[k] = v.clone();
            }
            o
        })
        .collect();
    serde_json::to_string(&full).unwrap()
}

fn observe_prefix() -> Vec<String> {
    let mut v: Vec<String> = ["compose", "-f", "docker-compose.yml"]
        .map(String::from)
        .to_vec();
    for p in cohost_control::compose::COMPOSE_PROFILES {
        v.extend(["--profile".to_string(), p.to_string()]);
    }
    v
}

/// The environment of every command over the workspace `cwd`: the base, the cleared overrides, the data folder and the version.
fn base_env(cwd: &std::path::Path) -> BTreeMap<String, String> {
    let data = cwd.join("data").display().to_string();
    [
        ("BASE", "1"),
        ("COHOST_DATA_DIR", data.as_str()),
        ("COHOST_VERSION", "0.0.0-test"),
        ("COHOST_ISOLATION", ""),
        ("KOKORO_IMAGE", ""),
        ("SPEACHES_IMAGE", ""),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

struct H {
    stack: StackController<ScriptExec, NoGpu>,
    exec: ScriptExec,
    cwd: tempfile::TempDir,
    phases: Arc<Mutex<Vec<(String, String)>>>,
}

/// `ps_answers`: the answers to `ps --all --format json`, the last repeating; `ps_q` and `inspect` answer the restart-count commands.
fn harness(
    ps_answers: Vec<Result<String, String>>,
    ps_q: Option<Result<String, String>>,
    inspect: Option<Result<String, String>>,
    stop_fail: Option<&'static str>,
) -> H {
    let n = Arc::new(Mutex::new(0usize));
    let exec = ScriptExec::new(move |file, args| {
        let has = |s: &str| args.iter().any(|a| a == s);
        let answer = |r: &Result<String, String>| match r {
            Ok(s) => out(s),
            Err(e) => fail(e),
        };
        if file == "docker" && args.first().map(String::as_str) == Some("inspect") {
            return inspect.as_ref().map(answer).unwrap_or_else(|| out(""));
        }
        if has("-q") {
            return ps_q.as_ref().map(answer).unwrap_or_else(|| out(""));
        }
        if has("ps") {
            let mut i = n.lock().unwrap();
            let a = ps_answers.get((*i).min(ps_answers.len() - 1)).unwrap();
            *i += 1;
            return answer(a);
        }
        if has("stop")
            && let Some(f) = stop_fail
        {
            return fail(f);
        }
        out("")
    });
    let cwd = tempfile::tempdir().unwrap();
    let phases: Arc<Mutex<Vec<(String, String)>>> = Default::default();
    let p = phases.clone();
    let stack = StackController::new(StackControllerOptions {
        runtime: ComposeRuntimeOptions {
            compose: ComposeBuilderOptions {
                exec: exec.clone(),
                files: common::shipped(cwd.path()),
                data_dir: cwd.path().to_path_buf().join("data"),
                version: "0.0.0-test".into(),
                env: [("BASE".to_string(), "1".to_string())].into(),
                on_path: Some(Box::new(|n, _| n == "docker")),
                observe: NoGpu,
                gpu: None,
            },
            manifest: None,
            provision: Arc::new(NoProvision::new()),
            warn: Some(Arc::new(|_| {})),
        },
        on_phase: Some(Arc::new(move |k, ph| {
            p.lock()
                .unwrap()
                .push((k.as_str().to_string(), ph.to_string()))
        })),
        on_output: None,
        clock: None,
    });
    H {
        stack,
        exec,
        cwd,
        phases,
    }
}

fn ok_ps(rows: &[Value]) -> Vec<Result<String, String>> {
    vec![Ok(ps(rows))]
}

// @spec CTRL-STACK-001, CTRL-STACK-008
#[tokio::test]
async fn status_runs_a_fixed_argv_with_a_10_second_timeout_and_parses_a_json_array() {
    let h = harness(
        ok_ps(&[
            json!({"Service": "redis", "State": "running", "Health": "healthy"}),
            json!({"Service": "models", "State": "exited", "ExitCode": 3}),
        ]),
        None,
        None,
        None,
    );
    let s = h.stack.status().await;
    assert_eq!(
        s,
        StackStatus {
            docker: DockerState {
                ok: true,
                detail: None
            },
            services: vec![
                ContainerStatus {
                    service: "redis".into(),
                    status: "running".into(),
                    health: Some("healthy".into()),
                    ..Default::default()
                },
                ContainerStatus {
                    service: "models".into(),
                    status: "exited".into(),
                    exit_code: Some(3),
                    ..Default::default()
                },
            ]
        }
    );
    let mut args = observe_prefix();
    args.extend(["ps", "--all", "--format", "json"].map(String::from));
    assert_eq!(
        h.exec.runs(),
        vec![Run {
            file: "docker".into(),
            args,
            env: base_env(h.cwd.path()),
            cwd: common::runtime_of(&h.cwd.path().join("data")),
            timeout_ms: Some(10_000)
        }]
    );
}

// @spec CTRL-STACK-008
#[tokio::test]
async fn status_accepts_one_object_per_line_and_an_empty_project() {
    let lines = [
        json!({"Service": "a", "State": "running", "Health": ""}),
        json!({"Service": "b", "State": "exited", "ExitCode": 1}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let s = harness(vec![Ok(lines)], None, None, None)
        .stack
        .status()
        .await;
    assert_eq!(
        s.services
            .iter()
            .map(|c| c.service.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    for empty in ["", "[]", "  \n"] {
        let s = harness(vec![Ok(empty.into())], None, None, None)
            .stack
            .status()
            .await;
        assert_eq!(
            s,
            StackStatus {
                docker: DockerState {
                    ok: true,
                    detail: None
                },
                services: vec![]
            },
            "{empty:?}"
        );
    }
}

// @spec CTRL-STACK-008
#[tokio::test]
async fn status_keeps_the_container_id_a_health_and_an_exit_code_only_where_they_mean_something() {
    let rows = vec![
        json!({"ID": "abc123", "Service": "a", "State": "exited", "ExitCode": 2, "Health": "unhealthy"}),
        json!({"ID": "", "Service": "b", "State": "running", "ExitCode": 5, "Health": ""}),
    ];
    let s = harness(ok_ps(&rows), None, None, None).stack.status().await;
    assert_eq!(
        s.services[0],
        ContainerStatus {
            service: "a".into(),
            status: "exited".into(),
            id: Some("abc123".into()),
            health: Some("unhealthy".into()),
            exit_code: Some(2),
            ..Default::default()
        }
    );
    assert_eq!(
        s.services[1],
        ContainerStatus {
            service: "b".into(),
            status: "running".into(),
            ..Default::default()
        },
        "an exit code only for an exited container"
    );
}

// @spec CTRL-STACK-008
#[tokio::test]
async fn status_that_fails_or_cannot_be_read_is_docker_unavailable_and_never_throws() {
    let s = harness(
        vec![Err("Cannot connect to the Docker daemon".into())],
        None,
        None,
        None,
    )
    .stack
    .status()
    .await;
    assert_eq!(
        s,
        StackStatus {
            docker: DockerState {
                ok: false,
                detail: Some("Cannot connect to the Docker daemon".into())
            },
            services: vec![]
        }
    );
    let bad = harness(vec![Ok("not json".into())], None, None, None)
        .stack
        .status()
        .await;
    assert!(!bad.docker.ok);
    assert!(
        bad.docker
            .detail
            .unwrap()
            .starts_with("cannot read docker compose ps output: ")
    );
    let wrong = harness(vec![Ok("[{\"Service\": 1}]".into())], None, None, None)
        .stack
        .status()
        .await;
    assert_eq!(
        wrong.docker.detail.as_deref(),
        Some("cannot read docker compose ps output: unexpected output from docker compose ps")
    );
    let long = harness(vec![Err("y".repeat(900))], None, None, None)
        .stack
        .status()
        .await;
    assert_eq!(long.docker.detail.unwrap().len(), 500);
}

const ID_A: &str = "aaaaaaaaaaaa";
const ID_B: &str = "bbbbbbbbbbbb";

fn env_json(entries: &[&str]) -> String {
    serde_json::to_string(&entries).unwrap()
}
fn iso(v: Value) -> String {
    format!(
        "COHOST_ISOLATION={}",
        if let Value::String(s) = &v {
            s.clone()
        } else {
            v.to_string()
        }
    )
}

fn two_rows() -> Vec<Result<String, String>> {
    ok_ps(&[
        json!({"Service": "redis", "State": "running", "Health": "healthy"}),
        json!({"Service": "cortex", "State": "restarting"}),
    ])
}

// @spec CTRL-STACK-014
#[tokio::test]
async fn restart_counts_come_from_ps_q_then_one_inspect_over_the_ids() {
    let inspect = format!(
        "cortex 7 \"\" {}\nredis 0 \"\" {}\n",
        env_json(&[]),
        env_json(&[])
    );
    let h = harness(
        two_rows(),
        Some(Ok(format!("{ID_A}\n{ID_B}\n"))),
        Some(Ok(inspect)),
        None,
    );
    let s = h.stack.status_with_restarts().await;
    assert_eq!(
        s.services[0],
        ContainerStatus {
            service: "redis".into(),
            status: "running".into(),
            health: Some("healthy".into()),
            restart_count: Some(0),
            overrides: Some(BTreeMap::new()),
            ..Default::default()
        }
    );
    assert_eq!(
        s.services[1],
        ContainerStatus {
            service: "cortex".into(),
            status: "restarting".into(),
            restart_count: Some(7),
            overrides: Some(BTreeMap::new()),
            ..Default::default()
        }
    );
    let runs = h.exec.runs();
    let q = runs
        .iter()
        .find(|r| r.args.iter().any(|a| a == "-q"))
        .unwrap();
    let mut want = observe_prefix();
    want.extend(["ps", "--all", "-q"].map(String::from));
    assert_eq!(q.args, want);
    assert_eq!(q.timeout_ms, Some(10_000));
    let inspect = runs.iter().find(|r| r.args[0] == "inspect").unwrap();
    assert_eq!(
        inspect.args,
        ["inspect", "--format", "{{index .Config.Labels \"com.docker.compose.service\"}} {{.RestartCount}} {{json (index .Config.Labels \"dev.codercoco.cohost.version\")}} {{json .Config.Env}}", ID_A, ID_B].map(String::from)
    );
    assert_eq!(inspect.timeout_ms, Some(10_000));
}

// @spec CTRL-STACK-014
#[tokio::test]
async fn only_ids_shaped_like_container_ids_reach_the_argv() {
    let h = harness(
        two_rows(),
        Some(Ok(format!(
            "{ID_A}\n--privileged\n; rm -rf /\nzz\n{}\n",
            "G".repeat(12)
        ))),
        Some(Ok(format!("redis 1 \"\" {}\n", env_json(&[])))),
        None,
    );
    h.stack.status_with_restarts().await;
    let runs = h.exec.runs();
    let inspect = runs.iter().find(|r| r.args[0] == "inspect").unwrap();
    assert_eq!(inspect.args[3..], [ID_A.to_string()]);
}

// @spec CTRL-STACK-014, CTRL-STACK-067
#[tokio::test]
async fn a_failing_ps_q_or_inspect_leaves_the_status_without_counts_or_versions_and_docker_down_skips_both()
 {
    let plain = vec![ContainerStatus {
        service: "redis".into(),
        status: "running".into(),
        health: Some("healthy".into()),
        ..Default::default()
    }];
    let one = || ok_ps(&[json!({"Service": "redis", "State": "running", "Health": "healthy"})]);
    assert_eq!(
        harness(one(), Some(Err("boom".into())), None, None)
            .stack
            .status_with_restarts()
            .await
            .services,
        plain
    );
    assert_eq!(
        harness(one(), Some(Ok(ID_A.into())), Some(Err("boom".into())), None)
            .stack
            .status_with_restarts()
            .await
            .services,
        plain
    );
    assert_eq!(
        harness(
            one(),
            Some(Ok(ID_A.into())),
            Some(Ok("garbage line without a count\n".into())),
            None
        )
        .stack
        .status_with_restarts()
        .await
        .services,
        plain
    );
    assert_eq!(
        harness(one(), Some(Ok(String::new())), None, None)
            .stack
            .status_with_restarts()
            .await
            .services,
        plain,
        "no ids: no inspect"
    );
    let down = harness(vec![Ok("not json".into())], None, None, None);
    assert!(!down.stack.status_with_restarts().await.docker.ok);
    assert_eq!(down.exec.runs().len(), 1);
}

// @spec CTRL-STACK-016
#[tokio::test]
async fn overrides_keep_only_the_isolation_names_of_the_manifest_with_a_value() {
    let rows =
        ["cortex", "avatar", "redis", "voice"].map(|s| json!({"Service": s, "State": "running"}));
    let inspect = [
        format!(
            "cortex 0 \"\" {}",
            env_json(&[
                "TOKEN=hunter2",
                &iso(
                    json!({"LLM_PROVIDER": "mock", "DISCORD_TOKEN": "hunter2", "VOICE_ENGINE": ""})
                )
            ])
        ),
        format!(
            "avatar 2 \"\" {}",
            env_json(&[&iso(json!({"AVATAR_DRIVER": "null"})), "LLM_PROVIDER=mock"])
        ),
        format!("redis 0 \"\" {}", env_json(&[])),
        format!("voice 0 \"\" {}", env_json(&[&iso(json!(""))])),
    ]
    .join("\n");
    let h = harness(ok_ps(&rows), Some(Ok(ID_A.into())), Some(Ok(inspect)), None);
    let s = h.stack.status_with_restarts().await;
    let of = |n: &str| s.services.iter().find(|c| c.service == n).unwrap().clone();
    let one = |k: &str, v: &str| Some(BTreeMap::from([(k.to_string(), v.to_string())]));
    assert_eq!(
        of("cortex").overrides,
        one("LLM_PROVIDER", "mock"),
        "other names and empty values are dropped"
    );
    assert_eq!(
        of("avatar").overrides,
        one("AVATAR_DRIVER", "null"),
        "a per-name variable is not read"
    );
    assert_eq!(
        of("redis").overrides,
        Some(BTreeMap::new()),
        "an absent entry reports none"
    );
    assert_eq!(
        of("voice").overrides,
        Some(BTreeMap::new()),
        "an empty entry reports none"
    );
    assert_eq!(of("avatar").restart_count, Some(2));
    assert!(
        !format!("{s:?}").contains("hunter2"),
        "no other environment entry reaches the status"
    );
}

// @spec CTRL-STACK-016
#[tokio::test]
async fn an_entry_that_is_not_a_json_object_leaves_the_container_without_overrides_its_count_kept()
{
    for entry in ["not json", "[1]", "null", "\"x\""] {
        let one = ok_ps(&[json!({"Service": "redis", "State": "running", "Health": "healthy"})]);
        let h = harness(
            one,
            Some(Ok(ID_A.into())),
            Some(Ok(format!(
                "redis 3 \"\" {}\n",
                env_json(&[&format!("COHOST_ISOLATION={entry}")])
            ))),
            None,
        );
        let c = h.stack.status_with_restarts().await.services[0].clone();
        assert_eq!(
            c,
            ContainerStatus {
                service: "redis".into(),
                status: "running".into(),
                health: Some("healthy".into()),
                restart_count: Some(3),
                ..Default::default()
            },
            "{entry}"
        );
    }
    let one = ok_ps(&[json!({"Service": "redis", "State": "running", "Health": "healthy"})]);
    let none = harness(
        one,
        Some(Ok(ID_A.into())),
        Some(Ok("redis 3 \"\" null\n".into())),
        None,
    )
    .stack
    .status_with_restarts()
    .await;
    assert_eq!(
        none.services[0].overrides,
        Some(BTreeMap::new()),
        "a container with no environment at all sets none"
    );
}

// @spec CTRL-STACK-014, CTRL-STACK-016
#[tokio::test]
async fn the_inspect_output_never_reaches_a_status_field_or_a_detail() {
    let secret = env_json(&["DISCORD_TOKEN=hunter2", "CONTROL_TOKEN=hunter2"]);
    let row = || ok_ps(&[json!({"Service": "redis", "State": "running"})]);
    let parsed = harness(
        row(),
        Some(Ok(ID_A.into())),
        Some(Ok(format!("redis 0 {secret}\n"))),
        None,
    )
    .stack
    .status_with_restarts()
    .await;
    let failed = harness(
        row(),
        Some(Ok(ID_A.into())),
        Some(Err(secret.clone())),
        None,
    )
    .stack
    .status_with_restarts()
    .await;
    let trailing = harness(
        row(),
        Some(Ok(ID_A.into())),
        Some(Ok(format!("redis 0 {secret} trailing\n"))),
        None,
    )
    .stack
    .status_with_restarts()
    .await;
    for r in [parsed, failed, trailing] {
        assert!(!format!("{r:?}").contains("hunter2"), "{r:?}");
    }
}

// @spec CTRL-STACK-006
#[tokio::test]
async fn stop_all_reports_stopping_and_runs_compose_stop_with_300_seconds() {
    let h = harness(ok_ps(&[]), None, None, None);
    let r = h.stack.stop_all().await;
    assert_eq!((r.ok, r.detail), (true, None));
    let mut args = observe_prefix();
    args.push("stop".into());
    assert_eq!(
        h.exec.runs(),
        vec![Run {
            file: "docker".into(),
            args,
            env: base_env(h.cwd.path()),
            cwd: common::runtime_of(&h.cwd.path().join("data")),
            timeout_ms: Some(300_000)
        }]
    );
    assert_eq!(
        *h.phases.lock().unwrap(),
        [("stop".to_string(), "stopping".to_string())]
    );
    let bad = harness(ok_ps(&[]), None, None, Some("boom"))
        .stack
        .stop_all()
        .await;
    assert_eq!((bad.ok, bad.detail.as_deref()), (false, Some("boom")));
}

// ---- restart-all

#[derive(Clone)]
struct Fake {
    log: Arc<Mutex<Vec<String>>>,
}
impl Runtime for Fake {
    async fn start(&self, id: &str, _: &StartOptions) -> RuntimeResult {
        self.log.lock().unwrap().push(format!("start {id}"));
        if id == "voice" {
            RuntimeResult::fail("boom")
        } else {
            RuntimeResult::ok()
        }
    }
    async fn stop(&self, id: &str) -> RuntimeResult {
        self.log.lock().unwrap().push(format!("stop {id}"));
        RuntimeResult::ok()
    }
    async fn restart(&self, id: &str, _: &StartOptions) -> RuntimeResult {
        self.log.lock().unwrap().push(format!("restart {id}"));
        RuntimeResult::ok()
    }
}
impl GroupResetter for Fake {
    async fn reset_group(&self, g: &str) -> Result<(), String> {
        self.log.lock().unwrap().push(format!("reset {g}"));
        Ok(())
    }
}
impl Audit for Fake {
    async fn record(&self, _: &LifecycleRecord) -> Result<(), String> {
        Ok(())
    }
}

type Controller = ServiceController<Fake, Fake, Fake>;

fn ctl() -> (Controller, Arc<Mutex<Vec<String>>>) {
    let f = Fake {
        log: Default::default(),
    };
    let log = f.log.clone();
    (
        ServiceController::new(ControllerOptions {
            runtime: f.clone(),
            groups: f.clone(),
            audit: None::<Fake>,
            by: "another".into(),
            advanced: false,
            manifest: None,
        }),
        log,
    )
}

fn svc_rows(rows: &[(&str, &str)]) -> Vec<Value> {
    rows.iter()
        .map(|(s, st)| json!({"Service": s, "State": st}))
        .collect()
}

// @spec CTRL-STACK-007, CTRL-STACK-010
#[tokio::test]
async fn restart_all_restarts_running_application_units_in_manifest_order_never_infra() {
    let rows = svc_rows(&[
        ("redis", "running"),
        ("ollama", "running"),
        ("cortex", "running"),
        ("chat", "running"),
        ("memory", "exited"),
        ("ears", "running"),
    ]);
    let h = harness(ok_ps(&rows), None, None, None);
    let (controller, log) = ctl();
    let r = h.stack.restart_all(&controller).await;
    assert_eq!(
        *log.lock().unwrap(),
        [
            "stop chat",
            "reset chat",
            "start chat",
            "stop cortex",
            "reset cortex",
            "start cortex",
            "stop ears",
            "reset ears",
            "start ears"
        ]
    );
    assert!(r.ok);
    assert_eq!(
        *h.phases.lock().unwrap(),
        [
            ("restart", "restarting chat"),
            ("restart", "restarting cortex"),
            ("restart", "restarting ears")
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
    assert_eq!(
        r.restarts
            .iter()
            .map(|x| (x.id.as_str(), x.ok))
            .collect::<Vec<_>>(),
        [("chat", true), ("cortex", true), ("ears", true)]
    );
}

// @spec CTRL-STACK-007
#[tokio::test]
async fn restart_all_continues_after_a_failure_and_names_each_one() {
    let rows = svc_rows(&[
        ("memory", "running"),
        ("voice", "running"),
        ("avatar", "running"),
    ]);
    let (controller, log) = ctl();
    let r = harness(ok_ps(&rows), None, None, None)
        .stack
        .restart_all(&controller)
        .await;
    assert!(!r.ok);
    assert!(r.detail.as_deref().unwrap().contains("voice: boom"));
    assert_eq!(
        *log.lock().unwrap(),
        [
            "restart memory",
            "stop voice",
            "reset voice",
            "start voice",
            "stop avatar",
            "reset avatar",
            "start avatar"
        ]
    );
    assert_eq!(
        r.restarts
            .iter()
            .map(|x| (x.id.as_str(), x.ok))
            .collect::<Vec<_>>(),
        [("memory", true), ("voice", false), ("avatar", true)]
    );
}

// @spec CTRL-STACK-007
#[tokio::test]
async fn restart_all_with_none_running_or_docker_down_fails_with_its_reason() {
    let (controller, log) = ctl();
    let r = harness(ok_ps(&svc_rows(&[("redis", "running")])), None, None, None)
        .stack
        .restart_all(&controller)
        .await;
    assert_eq!(
        (r.ok, r.detail.as_deref()),
        (false, Some("no application service is running"))
    );
    assert!(log.lock().unwrap().is_empty());
    let down = harness(vec![Err("daemon gone".into())], None, None, None)
        .stack
        .restart_all(&controller)
        .await;
    assert_eq!(
        (down.ok, down.detail.as_deref()),
        (false, Some("daemon gone"))
    );
}

// @spec CTRL-STACK-007
#[tokio::test]
async fn restart_all_uses_each_units_default_mode_and_never_isolates() {
    let _ = ActionOptions::default();
    let rows = svc_rows(&[("memory", "running")]);
    let (controller, log) = ctl();
    harness(ok_ps(&rows), None, None, None)
        .stack
        .restart_all(&controller)
        .await;
    assert_eq!(
        *log.lock().unwrap(),
        ["restart memory"],
        "memory resumes: a native restart, no env"
    );
}

// ---- the stack state

fn st(services: Vec<ContainerStatus>, docker_ok: bool) -> StackStatus {
    StackStatus {
        docker: DockerState {
            ok: docker_ok,
            detail: (!docker_ok).then(|| "x".to_string()),
        },
        services,
    }
}
fn run(service: &str, health: Option<&str>) -> ContainerStatus {
    ContainerStatus {
        service: service.into(),
        status: "running".into(),
        health: health.map(String::from),
        ..Default::default()
    }
}
fn exited(service: &str, code: i64) -> ContainerStatus {
    ContainerStatus {
        service: service.into(),
        status: "exited".into(),
        exit_code: Some(code),
        ..Default::default()
    }
}

// @spec CTRL-STACK-011
#[test]
fn the_stack_state_follows_its_precedence() {
    use cohost_control::stack::StackState::*;
    let s = |status: &StackStatus, r: Option<RunningAction>| stack_state(status, r);
    assert_eq!(
        s(&st(vec![], false), Some(RunningAction::Stop)),
        DockerUnavailable
    );
    assert_eq!(
        s(
            &st(vec![run("redis", Some("healthy"))], true),
            Some(RunningAction::Stop)
        ),
        Stopping
    );
    assert_eq!(
        s(
            &st(vec![run("redis", Some("healthy"))], true),
            Some(RunningAction::Launch)
        ),
        Starting
    );
    assert_eq!(s(&st(vec![], true), Some(RunningAction::Launch)), Starting);
    assert_eq!(s(&st(vec![], true), None), Down);
    assert_eq!(
        s(
            &st(vec![exited("redis", 0), run("models", None)], true),
            None
        ),
        Down
    );
    assert_eq!(
        s(
            &st(
                vec![
                    run("redis", Some("healthy")),
                    run("ollama", None),
                    exited("models", 1)
                ],
                true
            ),
            None
        ),
        Up
    );
    assert_eq!(
        s(
            &st(
                vec![
                    run("redis", Some("healthy")),
                    run("cortex", Some("starting"))
                ],
                true
            ),
            None
        ),
        Starting
    );
    assert_eq!(
        s(
            &st(
                vec![run("redis", Some("healthy")), exited("cortex", 1)],
                true
            ),
            None
        ),
        Degraded
    );
    assert_eq!(
        s(
            &st(
                vec![
                    run("redis", Some("healthy")),
                    ContainerStatus {
                        service: "tts".into(),
                        status: "restarting".into(),
                        ..Default::default()
                    }
                ],
                true
            ),
            None
        ),
        Degraded
    );
    assert_eq!(
        s(&st(vec![run("redis", Some("unhealthy"))], true), None),
        Degraded
    );
    assert_eq!(
        s(
            &st(
                vec![run("cortex", Some("starting")), exited("tts", 1)],
                true
            ),
            None
        ),
        Degraded
    );
}

// @spec CTRL-STACK-011
#[test]
fn the_state_names_are_the_ones_the_dashboard_shows() {
    use cohost_control::stack::StackState::*;
    let names: Vec<_> = [DockerUnavailable, Stopping, Starting, Down, Up, Degraded]
        .iter()
        .map(|s| s.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "docker-unavailable",
            "stopping",
            "starting",
            "down",
            "up",
            "degraded"
        ]
    );
}

// @spec CTRL-STACK-008
#[tokio::test]
async fn a_byte_order_mark_before_the_output_is_trimmed_as_javascript_trims_it() {
    let text = format!(
        "\u{FEFF}{}",
        ps(&[json!({"Service": "redis", "State": "exited", "ExitCode": 1.0})])
    );
    let s = harness(vec![Ok(text)], None, None, None)
        .stack
        .status()
        .await;
    assert!(s.docker.ok, "{:?}", s.docker.detail);
    assert_eq!(
        s.services[0].exit_code,
        Some(1),
        "a whole number written as a float is an exit code"
    );
}

// @spec CTRL-STACK-014
#[tokio::test]
async fn a_restart_count_beyond_u64_is_kept_as_the_largest_count() {
    let one = ok_ps(&[json!({"Service": "redis", "State": "running"})]);
    let h = harness(
        one,
        Some(Ok(ID_A.into())),
        Some(Ok(format!(
            "redis 99999999999999999999 \"\" {}\n",
            env_json(&[])
        ))),
        None,
    );
    assert_eq!(
        h.stack.status_with_restarts().await.services[0].restart_count,
        Some(u64::MAX)
    );
}

/// Hooks that count the reads that went through them.
struct Counting(Mutex<Vec<&'static str>>);

impl cohost_control::stack::StatusHooks for Counting {
    fn observed<'a>(
        &'a self,
        read: cohost_control::provision::BoxFuture<'a, StackStatus>,
    ) -> cohost_control::provision::BoxFuture<'a, StackStatus> {
        self.0.lock().unwrap().push("observed");
        read
    }
    fn exclusive<'a>(
        &'a self,
        read: cohost_control::provision::BoxFuture<'a, StackStatus>,
    ) -> cohost_control::provision::BoxFuture<'a, StackStatus> {
        self.0.lock().unwrap().push("exclusive");
        read
    }
}

// @spec CTRL-STACK-058
#[tokio::test]
async fn status_hooks_see_each_status_read_and_each_restart_count_read_once_and_the_plain_read_inside_the_latter_reaches_neither()
 {
    let row = json!({"Service": "redis", "State": "running", "Health": "healthy"});
    let h = harness(
        ok_ps(std::slice::from_ref(&row)),
        Some(Ok("aaaaaaaaaaaa\n".into())),
        Some(Ok("redis 2 \"\" []\n".into())),
        None,
    );
    let hooks = Arc::new(Counting(Mutex::default()));
    let stack = h.stack.with_status_hooks(hooks.clone());
    assert_eq!(stack.status().await.services.len(), 1);
    assert_eq!(*hooks.0.lock().unwrap(), ["observed"]);
    hooks.0.lock().unwrap().clear();
    let with = stack.status_with_restarts().await;
    assert_eq!(with.services[0].restart_count, Some(2));
    assert_eq!(*hooks.0.lock().unwrap(), ["exclusive"]);
    // A stop-all is no status read, and a restart-all reads the status through `observed`.
    hooks.0.lock().unwrap().clear();
    let _ = stack.restart_all(&NoRestart).await;
    assert_eq!(*hooks.0.lock().unwrap(), ["observed"]);
}

// @spec CTRL-STACK-058
#[tokio::test]
async fn a_controller_without_hooks_reads_as_before() {
    let h = harness(
        ok_ps(&[json!({"Service": "redis", "State": "running"})]),
        None,
        None,
        None,
    );
    assert_eq!(h.stack.status().await.services.len(), 1);
    assert_eq!(h.stack.status_with_restarts().await.services.len(), 1);
}

struct NoRestart;
impl cohost_control::stack::RestartUnit for NoRestart {
    async fn restart_unit(&self, _id: &str) -> cohost_control::controller::ControlResult {
        cohost_control::controller::ControlResult {
            ok: true,
            detail: None,
            refused: None,
        }
    }
}

// @spec CTRL-STACK-062
#[tokio::test]
async fn a_runtime_copy_that_cannot_be_written_is_docker_unavailable_and_an_action_fails_running_nothing()
 {
    let h = harness(ok_ps(&[]), None, None, None);
    std::fs::remove_dir_all(h.cwd.path().join("app/docker/stt-nemotron")).unwrap();
    let st = h.stack.status().await;
    assert!(!st.docker.ok);
    let detail = st.docker.detail.unwrap();
    assert!(
        detail.starts_with("the Compose files cannot be copied to the data folder: ")
            && detail.contains("stt-nemotron"),
        "{detail}"
    );
    let r = h.stack.stop_all().await;
    assert_eq!((r.ok, r.detail.as_deref()), (false, Some(detail.as_str())));
    assert!(h.exec.runs().is_empty(), "nothing ran");
}

// @spec CTRL-STACK-067
#[tokio::test]
async fn each_container_reports_the_version_label_of_its_image_and_none_when_it_has_none() {
    let rows = ["chat", "redis", "voice"].map(|s| json!({"Service": s, "State": "running"}));
    let inspect = [
        format!("chat 0 \"0.2.0\" {}", env_json(&[])),
        format!("redis 0 \"\" {}", env_json(&[])),
        format!("voice 1 not-json {}", env_json(&[])),
    ]
    .join("\n");
    let h = harness(ok_ps(&rows), Some(Ok(ID_A.into())), Some(Ok(inspect)), None);
    let got: Vec<(String, Option<String>, Option<u64>)> = h
        .stack
        .status_with_restarts()
        .await
        .services
        .into_iter()
        .map(|c| (c.service, c.version, c.restart_count))
        .collect();
    assert_eq!(
        got,
        [
            ("chat".to_string(), Some("0.2.0".to_string()), Some(0)),
            ("redis".to_string(), None, Some(0)),
            ("voice".to_string(), None, Some(1)),
        ]
    );
}

// @spec CTRL-STACK-068
#[test]
fn the_stack_versions_are_reported_only_when_one_differs_from_the_apps_sorted_by_precedence() {
    let with = |versions: &[Option<&str>]| StackStatus {
        docker: DockerState {
            ok: true,
            detail: None,
        },
        services: versions
            .iter()
            .enumerate()
            .map(|(i, v)| ContainerStatus {
                service: format!("s{i}"),
                status: if i % 2 == 0 { "running" } else { "exited" }.into(),
                version: v.map(String::from),
                ..Default::default()
            })
            .collect(),
    };
    assert_eq!(stack_versions(&with(&[]), "0.2.0"), None);
    assert_eq!(stack_versions(&with(&[None, None]), "0.2.0"), None);
    assert_eq!(
        stack_versions(&with(&[Some("0.2.0"), None, Some("0.2.0")]), "0.2.0"),
        None
    );
    assert_eq!(
        stack_versions(
            &with(&[
                Some("0.10.0"),
                Some("0.2.0"),
                Some("0.2.0-rc.1"),
                None,
                Some("0.9.1"),
                Some("0.2.0")
            ]),
            "0.2.0"
        ),
        Some(
            ["0.2.0-rc.1", "0.2.0", "0.9.1", "0.10.0"]
                .map(String::from)
                .to_vec()
        ),
        "the app's own is listed when a container carries it; an exited container counts"
    );
    assert_eq!(
        stack_versions(&with(&[Some("0.1.0")]), "0.2.0"),
        Some(vec!["0.1.0".to_string()]),
        "the app's own is not listed when no container carries it"
    );
    let order = [
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
    ];
    for w in order.windows(2) {
        assert_eq!(
            semver_cmp(w[0], w[1]),
            std::cmp::Ordering::Less,
            "{} < {}",
            w[0],
            w[1]
        );
    }
}
