//! The Compose runtime (CTRL-RUNTIME-001 to 013, 016, 018): `up`, `stop`, `restart` and the one-shot jobs through the argv builder, the
//! provisioner and the exec. Ported from `runtime.test.ts`.
mod common;
use cohost_control::compose::ComposeBuilderOptions;
use cohost_control::controller::{RuntimeResult, StartOptions};
use cohost_control::manifest::service_manifest;
use cohost_control::provision::{BoxFuture, NoProvision, OneShot, Prepared, Provisioner};
use cohost_control::runtime::{ComposeRuntime, ComposeRuntimeOptions};
use common::{NoGpu, ScriptExec, base, fail, observe, out};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

fn runtime_with(
    exec: &ScriptExec,
    provision: Arc<dyn Provisioner + Send + Sync>,
    env: &[(&str, &str)],
    on_path: fn(&str) -> bool,
) -> (ComposeRuntime<ScriptExec, NoGpu>, tempfile::TempDir) {
    let ws = tempfile::tempdir().unwrap();
    let rt = ComposeRuntime::new(ComposeRuntimeOptions {
        compose: ComposeBuilderOptions {
            exec: exec.clone(),
            files: common::shipped(ws.path()),
            data_dir: ws.path().to_path_buf().join("data"),
            version: "0.0.0-test".into(),
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            on_path: Some(Box::new(move |n, _| on_path(n))),
            observe: NoGpu,
            gpu: None,
        },
        manifest: None,
        provision,
        warn: Some(Arc::new(|_| {})),
    });
    (rt, ws)
}

fn has_docker(n: &str) -> bool {
    n == "docker"
}

fn runtime(exec: &ScriptExec) -> (ComposeRuntime<ScriptExec, NoGpu>, tempfile::TempDir) {
    runtime_with(exec, Arc::new(NoProvision::new()), &[], has_docker)
}

fn quiet() -> ScriptExec {
    ScriptExec::new(|_, _| out(""))
}

fn files_and_args(exec: &ScriptExec) -> Vec<Vec<String>> {
    exec.runs()
        .iter()
        .map(|r| {
            std::iter::once(r.file.clone())
                .chain(r.args.iter().cloned())
                .collect()
        })
        .collect()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn with(prefix: Vec<String>, rest: &[&str]) -> Vec<String> {
    prefix
        .into_iter()
        .chain(rest.iter().map(|x| x.to_string()))
        .collect()
}

fn preset(pairs: &[(&str, &str)]) -> StartOptions {
    StartOptions {
        env: Some(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ),
    }
}

// @spec CTRL-RUNTIME-001, CTRL-STACK-032
#[tokio::test]
async fn exact_argv_for_start_stop_restart_up_in_start_scope_stop_and_restart_in_observe_scope() {
    let exec = quiet();
    let (rt, _ws) = runtime(&exec);
    assert_eq!(
        rt.start("cortex", &StartOptions::default()).await,
        RuntimeResult::ok()
    );
    rt.stop("cortex").await;
    rt.restart("cortex", &StartOptions::default()).await;
    assert_eq!(
        files_and_args(&exec),
        vec![
            with(s(&["docker"]), &[])
                .into_iter()
                .chain(base())
                .chain(s(&["up", "-d", "cortex"]))
                .collect::<Vec<_>>(),
            with(s(&["docker"]), &[])
                .into_iter()
                .chain(observe())
                .chain(s(&["stop", "cortex"]))
                .collect::<Vec<_>>(),
            with(s(&["docker"]), &[])
                .into_iter()
                .chain(observe())
                .chain(s(&["restart", "cortex"]))
                .collect::<Vec<_>>(),
        ]
    );
}

// @spec CTRL-RUNTIME-001, CTRL-STACK-032
#[tokio::test]
async fn a_start_of_an_optional_service_its_settings_turn_off_still_names_its_profile() {
    use cohost_control::compose::{ServiceDerivation, StartPlan};
    let exec = quiet();
    let mut plan = NoProvision::new().0;
    plan = StartPlan {
        derivation: vec![
            ServiceDerivation {
                service: "eyes",
                on: true,
                reason: None,
            },
            ServiceDerivation {
                service: "connector-discord",
                on: false,
                reason: Some("connections.discord.enabled is false".into()),
            },
        ],
        ..plan
    };
    let (rt, _ws) = runtime_with(&exec, Arc::new(NoProvision(plan)), &[], has_docker);
    rt.start(
        "connector-discord",
        &preset(&[("CONNECTIONS_DISCORD_ENABLED", "false")]),
    )
    .await;
    rt.restart("eyes", &preset(&[("VISION_ENABLED", "false")]))
        .await;
    rt.start("cortex", &StartOptions::default()).await;
    let args: Vec<_> = exec.runs().into_iter().map(|r| r.args).collect();
    assert_eq!(
        args,
        vec![
            with(
                base(),
                &[
                    "--profile",
                    "eyes",
                    "--profile",
                    "discord",
                    "up",
                    "-d",
                    "connector-discord"
                ]
            ),
            with(
                base(),
                &["--profile", "eyes", "up", "-d", "--force-recreate", "eyes"]
            ),
            with(base(), &["--profile", "eyes", "up", "-d", "cortex"]),
        ]
    );
}

// @spec CTRL-RUNTIME-004
#[tokio::test]
async fn crafted_ids_are_rejected_without_exec() {
    let exec = quiet();
    let (rt, _ws) = runtime(&exec);
    for id in ["nope", "cortex; rm -rf /", "$(id)", "--help"] {
        let r = rt.start(id, &StartOptions::default()).await;
        assert!(!r.ok, "{id}");
        assert_eq!(
            r.detail.as_deref(),
            Some(format!("unknown service: {}", serde_json::to_string(id).unwrap()).as_str())
        );
    }
    assert!(exec.runs().is_empty());
}

// @spec CTRL-RUNTIME-002
#[tokio::test]
async fn an_isolation_preset_goes_in_the_child_env_and_restart_recreates() {
    let exec = quiet();
    let (rt, _ws) = runtime_with(
        &exec,
        Arc::new(NoProvision::new()),
        &[("A", "1")],
        has_docker,
    );
    rt.restart("cortex", &preset(&[("LLM_PROVIDER", "mock")]))
        .await;
    let r = &exec.runs()[0];
    assert_eq!(
        r.args,
        with(base(), &["up", "-d", "--force-recreate", "cortex"])
    );
    assert_eq!(r.env["COHOST_ISOLATION"], "{\"LLM_PROVIDER\":\"mock\"}");
    assert_eq!(r.env["A"], "1");
}

// @spec CTRL-RUNTIME-009
#[tokio::test]
async fn a_preset_is_the_one_cohost_isolation_variable_and_no_per_name_variable_is_set() {
    let exec = quiet();
    let (rt, _ws) = runtime(&exec);
    rt.start("avatar", &preset(&[("AVATAR_DRIVER", "null")]))
        .await;
    rt.restart(
        "eyes",
        &preset(&[("VISION_ENABLED", "false"), ("VISION_PROVIDER", "stub")]),
    )
    .await;
    rt.start(
        "ears",
        &preset(&[("EARS_SOURCES", "[]"), ("EARS_STT_ENGINE", "stub")]),
    )
    .await;
    let got: Vec<serde_json::Value> = exec
        .runs()
        .iter()
        .map(|r| serde_json::from_str(&r.env["COHOST_ISOLATION"]).unwrap())
        .collect();
    assert_eq!(
        got,
        vec![
            serde_json::json!({"AVATAR_DRIVER": "null"}),
            serde_json::json!({"VISION_ENABLED": "false", "VISION_PROVIDER": "stub"}),
            serde_json::json!({"EARS_SOURCES": "[]", "EARS_STT_ENGINE": "stub"}),
        ]
    );
    for r in exec.runs() {
        for (name, _) in cohost_config::pipeline::ISOLATION_OVERRIDES {
            assert!(!r.env.contains_key(name), "{name} is set on no process");
        }
    }
}

// @spec CTRL-RUNTIME-009
#[tokio::test]
async fn every_manifest_preset_is_accepted_and_a_name_that_is_no_override_fails_without_running_docker()
 {
    let exec = quiet();
    let (rt, _ws) = runtime(&exec);
    for def in service_manifest() {
        let opts = StartOptions {
            env: Some(
                def.isolated_env
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            ),
        };
        assert_eq!(
            rt.start(def.id, &opts).await,
            RuntimeResult::ok(),
            "{}",
            def.id
        );
    }
    let before = exec.runs().len();
    let bad = rt
        .start("cortex", &preset(&[("LLM_PROVIDER_TYPO", "mock")]))
        .await;
    assert!(!bad.ok);
    assert!(bad.detail.unwrap().contains("LLM_PROVIDER_TYPO"));
    assert_eq!(exec.runs().len(), before);
}

// @spec CTRL-RUNTIME-003
#[tokio::test]
async fn a_failing_command_is_not_ok_with_stderr_as_the_detail() {
    let exec = ScriptExec::new(|_, _| fail("no such service"));
    let (rt, _ws) = runtime(&exec);
    assert_eq!(
        rt.start("cortex", &StartOptions::default()).await,
        RuntimeResult::fail("no such service")
    );
}

// ---- the one-shots

#[derive(Default)]
struct Docker {
    status: Option<&'static str>,
    stdout: &'static str,
    stderr: &'static str,
    run_fail: Option<&'static str>,
    wait_fail: bool,
}

/// A docker stand-in for a one-shot: `compose run -d` starts the container, `wait` prints `status`, `logs -f` prints `stdout` and
/// `stderr`, and anything else succeeds.
fn one_shot_docker(d: Docker) -> ScriptExec {
    ScriptExec::new(move |_file, args| {
        if let Some(why) = d.run_fail
            && args[0] == "compose"
            && args.iter().any(|a| a == "run")
        {
            return fail(why);
        }
        if args[0] == "wait" {
            if d.wait_fail {
                return fail("timed out after 1800000 ms");
            }
            return out(&format!("{}\n", d.status.unwrap_or("0")));
        }
        if args[0] == "logs" {
            return Ok(cohost_control::exec::ExecOutput {
                stdout: d.stdout.into(),
                stderr: d.stderr.into(),
            });
        }
        out("")
    })
}

/// A provisioner that records the one-shot it is asked to deliver to, and can fail the delivery.
struct Recording {
    seen: Arc<Mutex<Vec<Option<OneShot>>>>,
    fail: Option<&'static str>,
    asked: Arc<Mutex<usize>>,
    refuse: Option<&'static str>,
}

impl Provisioner for Recording {
    fn before(&self) -> BoxFuture<'_, Result<Prepared, String>> {
        *self.asked.lock().unwrap() += 1;
        let (seen, fail, refuse) = (self.seen.clone(), self.fail, self.refuse);
        Box::pin(async move {
            if let Some(r) = refuse {
                return Err(r.to_string());
            }
            let plan = NoProvision::new().0;
            Ok(Prepared::new(plan, move |one| {
                Box::pin(async move {
                    seen.lock().unwrap().push(one);
                    fail.map_or_else(RuntimeResult::ok, RuntimeResult::fail)
                })
            }))
        })
    }
}

type Seen = Arc<Mutex<Vec<Option<OneShot>>>>;
type Asked = Arc<Mutex<usize>>;

fn recording(fail: Option<&'static str>, refuse: Option<&'static str>) -> (Recording, Seen, Asked) {
    let seen: Arc<Mutex<Vec<Option<OneShot>>>> = Default::default();
    let asked: Arc<Mutex<usize>> = Default::default();
    (
        Recording {
            seen: seen.clone(),
            fail,
            asked: asked.clone(),
            refuse,
        },
        seen,
        asked,
    )
}

// @spec CTRL-RUNTIME-010, CTRL-RUNTIME-018
#[tokio::test]
async fn consolidate_runs_the_one_shot_delivers_the_memory_message_then_follows_and_waits_with_a_long_timeout()
 {
    let d = one_shot_docker(Docker {
        stdout: "starting\nconsolidate completed\n\n",
        ..Default::default()
    });
    let (p, seen, _) = recording(None, None);
    let (rt, _ws) = runtime_with(&d, Arc::new(p), &[], has_docker);
    assert_eq!(
        rt.consolidate().await,
        RuntimeResult {
            ok: true,
            detail: Some("consolidate completed".into())
        }
    );
    let runs = d.runs();
    let run = &runs[0];
    let n = base().len() + 2;
    assert_eq!(
        run.args[..n],
        with(base(), &["--profile", "maintenance"])[..],
        "the one-shot's own profile"
    );
    let tail = &run.args[n..];
    assert_eq!(tail[..4], s(&["run", "-d", "--rm", "--name"])[..]);
    let name = tail[4].clone();
    assert!(
        name.starts_with("cohost-consolidate-")
            && name["cohost-consolidate-".len()..]
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && name.len() > "cohost-consolidate-".len(),
        "{name}"
    );
    assert_eq!(tail[5], "consolidate");
    assert_eq!(
        tail.len(),
        6,
        "the argv is fixed apart from the generated name"
    );
    let one = seen.lock().unwrap()[0].clone().unwrap();
    assert_eq!(
        (one.name.as_str(), one.unit.as_str()),
        (name.as_str(), "memory")
    );
    let wait = runs.iter().find(|r| r.args[0] == "wait").unwrap();
    let logs = runs.iter().find(|r| r.args[0] == "logs").unwrap();
    assert_eq!(wait.args, s(&["wait", &name]));
    assert_eq!(logs.args, s(&["logs", "-f", &name]));
    assert_eq!(wait.timeout_ms, Some(30 * 60_000));
    assert_eq!(logs.timeout_ms, Some(30 * 60_000));
}

// @spec CTRL-RUNTIME-011
#[tokio::test]
async fn reembed_behaves_as_consolidate_with_the_reembed_service_and_reports_the_failures_output_tail()
 {
    let d = one_shot_docker(Docker {
        stdout: "x\nreembed completed\n",
        ..Default::default()
    });
    let (rt, _ws) = runtime(&d);
    assert_eq!(
        rt.reembed().await,
        RuntimeResult {
            ok: true,
            detail: Some("reembed completed".into())
        }
    );
    assert_eq!(d.runs()[0].args.last().unwrap(), "reembed");
    let failed = one_shot_docker(Docker {
        status: Some("1"),
        stderr: " boom \n",
        ..Default::default()
    });
    let (rt, _ws) = runtime(&failed);
    assert_eq!(rt.reembed().await, RuntimeResult::fail("boom"));
}

// @spec CTRL-RUNTIME-010
#[tokio::test]
async fn a_failing_consolidate_reports_stderr_else_the_stdout_tail_else_the_status_cut_to_500() {
    let run = |d: Docker| async move {
        let exec = one_shot_docker(d);
        let (rt, _ws) = runtime(&exec);
        rt.consolidate().await
    };
    assert_eq!(
        run(Docker {
            status: Some("1"),
            stderr: " no such table \n",
            ..Default::default()
        })
        .await,
        RuntimeResult::fail("no such table")
    );
    assert_eq!(
        run(Docker {
            status: Some("1"),
            stdout: "a\nconsolidate failed\n",
            ..Default::default()
        })
        .await,
        RuntimeResult::fail("consolidate failed")
    );
    assert_eq!(
        run(Docker {
            status: Some("3"),
            ..Default::default()
        })
        .await,
        RuntimeResult::fail("exit 3")
    );
    let long: &'static str = Box::leak("x".repeat(900).into_boxed_str());
    assert_eq!(
        run(Docker {
            status: Some("1"),
            stderr: long,
            ..Default::default()
        })
        .await
        .detail
        .unwrap()
        .len(),
        500
    );
    assert_eq!(
        run(Docker {
            run_fail: Some(" no such service \n"),
            ..Default::default()
        })
        .await,
        RuntimeResult::fail("no such service")
    );
    assert_eq!(
        run(Docker {
            status: Some("oops"),
            ..Default::default()
        })
        .await,
        RuntimeResult::fail("exit oops"),
        "a status that is not a number is reported as printed"
    );

    let d = one_shot_docker(Docker::default());
    let (p, _, _) = recording(
        Some("the credentials of memory could not be delivered (docker exec exited 1)"),
        None,
    );
    let (rt, _ws) = runtime_with(&d, Arc::new(p), &[], has_docker);
    assert_eq!(
        rt.consolidate().await,
        RuntimeResult::fail(
            "the credentials of memory could not be delivered (docker exec exited 1)"
        )
    );
    let name = d.runs()[0].args[d.runs()[0].args.len() - 2].clone();
    assert!(
        d.runs()
            .iter()
            .any(|r| r.args.join(" ") == format!("rm -f {name}")),
        "a container waiting for a delivery that failed is removed"
    );
}

// @spec CTRL-RUNTIME-010, CTRL-RUNTIME-018
#[tokio::test]
async fn a_one_shot_whose_docker_wait_fails_or_times_out_is_removed_and_reported() {
    let d = one_shot_docker(Docker {
        wait_fail: true,
        ..Default::default()
    });
    let (rt, _ws) = runtime(&d);
    let r = rt.consolidate().await;
    let name = d.runs()[0].args[d.runs()[0].args.len() - 2].clone();
    assert!(!r.ok);
    let detail = r.detail.unwrap();
    assert!(
        detail.starts_with("consolidate did not finish (")
            && detail.ends_with(&format!("its container {name} was removed")),
        "{detail}"
    );
    assert!(
        d.runs()
            .iter()
            .any(|c| c.args.join(" ") == format!("rm -f {name}")),
        "the container is removed"
    );
}

// @spec CTRL-RUNTIME-023
#[tokio::test]
async fn reflect_behaves_as_consolidate_with_the_reflect_service_and_the_memory_units_message() {
    let d = one_shot_docker(Docker {
        stdout: "the block\nreflect: wrote a block of 3 bullets for the app to apply\n",
        ..Default::default()
    });
    let (p, seen, _) = recording(None, None);
    let (rt, _ws) = runtime_with(&d, Arc::new(p), &[], has_docker);
    assert_eq!(
        rt.reflect().await,
        RuntimeResult {
            ok: true,
            detail: Some("reflect: wrote a block of 3 bullets for the app to apply".into())
        }
    );
    let runs = d.runs();
    let n = base().len() + 2;
    assert_eq!(
        runs[0].args[..n],
        with(base(), &["--profile", "maintenance"])[..],
        "the one-shot's own profile"
    );
    let tail = &runs[0].args[n..];
    assert_eq!(tail[..4], s(&["run", "-d", "--rm", "--name"])[..]);
    let name = tail[4].clone();
    assert!(name.starts_with("cohost-reflect-"), "{name}");
    assert_eq!(tail[5..], s(&["reflect"])[..]);
    let one = seen.lock().unwrap()[0].clone().unwrap();
    assert_eq!(
        (one.name.as_str(), one.unit.as_str()),
        (name.as_str(), "memory")
    );
    let wait = runs.iter().find(|r| r.args[0] == "wait").unwrap();
    assert_eq!(wait.args, s(&["wait", &name]));
    assert_eq!(wait.timeout_ms, Some(30 * 60_000));
    let failed = one_shot_docker(Docker {
        status: Some("1"),
        stderr: " boom \n",
        ..Default::default()
    });
    let (rt, _ws) = runtime(&failed);
    assert_eq!(rt.reflect().await, RuntimeResult::fail("boom"));
}

// @spec CTRL-STACK-061, STORE-OUT-001
#[tokio::test]
async fn data_memory_exists_before_the_reflect_one_shot_runs_and_no_other_action_creates_it() {
    let ws_seen = Arc::new(Mutex::new(None::<bool>));
    let exec = quiet();
    let (rt, ws) = runtime(&exec);
    rt.start("memory", &StartOptions::default()).await;
    rt.consolidate().await;
    rt.reembed().await;
    assert!(
        !ws.path().join("data/memory").exists(),
        "only a reflect creates data/memory"
    );
    // The directory is there when `docker compose run` is called, not only afterwards.
    let (dir, seen) = (ws.path().join("data/memory"), ws_seen.clone());
    let d = ScriptExec::new(move |_f, args| {
        if args[0] == "compose" && args.iter().any(|a| a == "run") {
            *seen.lock().unwrap() = Some(dir.is_dir());
        }
        out(if args[0] == "wait" { "0\n" } else { "" })
    });
    let rt = ComposeRuntime::new(ComposeRuntimeOptions {
        compose: ComposeBuilderOptions {
            exec: d.clone(),
            files: common::shipped(ws.path()),
            data_dir: ws.path().to_path_buf().join("data"),
            version: "0.0.0-test".into(),
            env: BTreeMap::new(),
            on_path: Some(Box::new(|n, _| n == "docker")),
            observe: NoGpu,
            gpu: None,
        },
        manifest: None,
        provision: Arc::new(NoProvision::new()),
        warn: Some(Arc::new(|_| {})),
    });
    assert!(rt.reflect().await.ok);
    assert_eq!(*ws_seen.lock().unwrap(), Some(true));
    assert!(ws.path().join("data/memory").is_dir());
    assert!(rt.reflect().await.ok, "an existing directory is kept");
}

// @spec CTRL-STACK-061
#[tokio::test]
async fn a_data_memory_that_cannot_be_created_runs_no_docker_command_and_names_the_directory_and_the_cause()
 {
    let exec = quiet();
    let (rt, ws) = runtime(&exec);
    std::fs::create_dir(ws.path().join("data")).unwrap();
    std::fs::write(
        ws.path().join("data/memory"),
        "a file where the directory belongs",
    )
    .unwrap();
    let r = rt.reflect().await;
    assert!(!r.ok);
    let detail = r.detail.unwrap();
    assert!(
        detail.contains(&ws.path().join("data/memory").display().to_string())
            && detail.contains("EEXIST"),
        "{detail}"
    );
    assert!(exec.runs().is_empty(), "{:?}", files_and_args(&exec));
}

// @spec CTRL-RUNTIME-014
#[tokio::test]
async fn a_refusal_or_a_projection_failure_runs_no_docker_command_and_stop_asks_no_provisioner() {
    let d = one_shot_docker(Docker::default());
    let (p, _, asked) = recording(
        None,
        Some("the environment defines CONTROL_TOKEN: unset it"),
    );
    let (rt, _ws) = runtime_with(&d, Arc::new(p), &[], has_docker);
    for r in [
        rt.start("cortex", &StartOptions::default()).await,
        rt.restart("cortex", &StartOptions::default()).await,
        rt.consolidate().await,
        rt.reembed().await,
        rt.reflect().await,
    ] {
        assert_eq!(
            r,
            RuntimeResult::fail("the environment defines CONTROL_TOKEN: unset it")
        );
    }
    assert!(d.runs().is_empty());
    assert!(rt.stop("cortex").await.ok);
    assert_eq!(*asked.lock().unwrap(), 5, "stop asks nothing");
    assert_eq!(
        d.runs().iter().map(|c| c.args.clone()).collect::<Vec<_>>(),
        vec![with(observe(), &["stop", "cortex"])]
    );
}

// @spec CTRL-STACK-012
#[tokio::test]
async fn with_no_docker_found_every_action_names_stack_docker_bin_without_exec() {
    let exec = quiet();
    let (rt, _ws) = runtime_with(&exec, Arc::new(NoProvision::new()), &[], |_| false);
    for r in [
        rt.start("cortex", &StartOptions::default()).await,
        rt.stop("cortex").await,
        rt.restart("cortex", &StartOptions::default()).await,
        rt.consolidate().await,
    ] {
        assert!(!r.ok);
        assert!(r.detail.unwrap().contains("stack.docker_bin"));
    }
    assert!(exec.runs().is_empty());
}

// @spec CTRL-RUNTIME-016
#[tokio::test]
async fn data_logs_exists_before_a_start_runs_and_a_stop_creates_nothing() {
    let exec = quiet();
    let (rt, ws) = runtime(&exec);
    assert!(rt.stop("cortex").await.ok);
    assert!(
        !ws.path().join("data/logs").exists(),
        "stop creates nothing"
    );
    assert!(rt.start("cortex", &StartOptions::default()).await.ok);
    assert!(ws.path().join("data/logs").is_dir());
}

// @spec CTRL-RUNTIME-016
#[tokio::test]
async fn a_data_logs_that_cannot_be_created_is_a_warning_and_the_command_still_runs() {
    let exec = quiet();
    let warnings = Arc::new(Mutex::new(Vec::<String>::new()));
    let ws = tempfile::tempdir().unwrap();
    std::fs::create_dir(ws.path().join("data")).unwrap();
    std::fs::write(
        ws.path().join("data/logs"),
        "a file where the directory belongs",
    )
    .unwrap();
    let w = warnings.clone();
    let rt = ComposeRuntime::new(ComposeRuntimeOptions {
        compose: ComposeBuilderOptions {
            exec: exec.clone(),
            files: common::shipped(ws.path()),
            data_dir: ws.path().to_path_buf().join("data"),
            version: "0.0.0-test".into(),
            env: BTreeMap::new(),
            on_path: Some(Box::new(|n, _| n == "docker")),
            observe: NoGpu,
            gpu: None,
        },
        manifest: None,
        provision: Arc::new(NoProvision::new()),
        warn: Some(Arc::new(move |m| w.lock().unwrap().push(m.to_string()))),
    });
    assert!(rt.start("cortex", &StartOptions::default()).await.ok);
    assert_eq!(exec.runs().len(), 1, "docker compose still ran");
    let w = warnings.lock().unwrap();
    assert_eq!(w.len(), 1);
    assert!(w[0].contains("data/logs") && w[0].contains("EEXIST"));
}

// @spec CTRL-RUNTIME-012
#[tokio::test]
async fn a_windows_docker_exe_names_the_forwarded_variables_once_in_wslenv() {
    struct Exe;
    impl cohost_control::compose::StackReader for Exe {
        async fn read(&self) -> Result<Option<cohost_control::compose::StackSettings>, String> {
            Ok(Some(cohost_control::compose::StackSettings {
                gpu: cohost_control::compose::Gpu::Off,
                docker_bin: cohost_control::compose::DockerSetting::DockerExe,
                ..cohost_control::compose::STACK_DEFAULTS
            }))
        }
    }
    let names = "COHOST_ISOLATION:KOKORO_IMAGE:SPEACHES_IMAGE:COHOST_DATA_DIR/p:COHOST_VERSION";
    let run = |env: Vec<(&'static str, &'static str)>,
               preset_pairs: Vec<(&'static str, &'static str)>| async move {
        let exec = quiet();
        let ws = tempfile::tempdir().unwrap();
        let mut stack = cohost_control::compose::StackSettings {
            gpu: cohost_control::compose::Gpu::Off,
            docker_bin: cohost_control::compose::DockerSetting::DockerExe,
            ..cohost_control::compose::STACK_DEFAULTS
        };
        stack.docker_bin = cohost_control::compose::DockerSetting::DockerExe;
        let mut plan = NoProvision::new().0;
        plan.stack = stack;
        let rt = ComposeRuntime::new(ComposeRuntimeOptions {
            compose: ComposeBuilderOptions {
                exec: exec.clone(),
                files: common::shipped(ws.path()),
                data_dir: ws.path().to_path_buf().join("data"),
                version: "0.0.0-test".into(),
                env: env
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                on_path: Some(Box::new(|_, _| true)),
                observe: Exe,
                gpu: None,
            },
            manifest: None,
            provision: Arc::new(NoProvision(plan)),
            warn: None,
        });
        rt.start("mouth", &preset(&preset_pairs)).await;
        exec.runs()[0].env.clone()
    };
    let mouth = vec![
        ("MOUTH_DISCORD_ENABLED", "false"),
        ("MOUTH_DRYRUN_ENABLED", "true"),
    ];
    let exe = run(vec![], mouth.clone()).await;
    assert_eq!(exe["WSLENV"], names);
    assert_eq!(
        exe["COHOST_ISOLATION"],
        "{\"MOUTH_DISCORD_ENABLED\":\"false\",\"MOUTH_DRYRUN_ENABLED\":\"true\"}"
    );
    assert_eq!(
        run(vec![("WSLENV", "PATH/l")], mouth.clone()).await["WSLENV"],
        format!("PATH/l:{names}")
    );
    assert_eq!(
        run(vec![("WSLENV", "PATH/l:COHOST_ISOLATION/u")], mouth.clone()).await["WSLENV"],
        "PATH/l:COHOST_ISOLATION/u:KOKORO_IMAGE:SPEACHES_IMAGE:COHOST_DATA_DIR/p:COHOST_VERSION",
        "named once"
    );
    let empty = run(vec![], vec![]).await;
    assert_eq!(
        empty["COHOST_ISOLATION"], "",
        "an empty preset encodes as the empty string"
    );
    assert_eq!(empty["WSLENV"], names);
}

// @spec CTRL-RUNTIME-013
#[tokio::test]
async fn every_action_without_a_preset_sets_the_isolation_variable_to_the_empty_string_over_an_ambient_value()
 {
    let exec = quiet();
    let (rt, _ws) = runtime_with(
        &exec,
        Arc::new(NoProvision::new()),
        &[("COHOST_ISOLATION", "{\"CHAT_SOURCES\":\"[fake]\"}")],
        has_docker,
    );
    rt.start("chat", &StartOptions::default()).await;
    rt.start("chat", &StartOptions { env: Some(vec![]) }).await;
    rt.stop("chat").await;
    rt.restart("chat", &StartOptions::default()).await;
    rt.consolidate().await;
    rt.reembed().await;
    // The one-shots also run `docker wait` and `docker logs`, which are no Compose command and read no isolation.
    let compose: Vec<_> = exec
        .runs()
        .into_iter()
        .filter(|r| r.args[0] == "compose")
        .collect();
    assert_eq!(compose.len(), 6);
    for c in &compose {
        assert_eq!(c.env["COHOST_ISOLATION"], "", "{}", c.args.join(" "));
    }
    rt.start("chat", &preset(&[("CHAT_SOURCES", "[fake]")]))
        .await;
    let runs = exec.runs();
    let seventh = runs
        .iter()
        .filter(|r| r.args[0] == "compose")
        .nth(6)
        .unwrap();
    assert_eq!(
        seventh.env["COHOST_ISOLATION"], "{\"CHAT_SOURCES\":\"[fake]\"}",
        "a preset replaces the ambient value too"
    );
}

// @spec CTRL-RUNTIME-010
#[tokio::test]
async fn a_cancelled_one_shot_stops_waiting_and_following_its_container() {
    use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput};
    use std::sync::atomic::{AtomicUsize, Ordering};
    /// An exec whose `wait` and `logs` never end until their future is dropped, counting the ones in flight.
    #[derive(Clone, Default)]
    struct Hanging(Arc<AtomicUsize>);
    struct Live(Arc<AtomicUsize>);
    impl Drop for Live {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    impl Exec for Hanging {
        async fn exec(
            &self,
            _file: &str,
            args: &[String],
            _opts: &ExecOptions,
        ) -> Result<ExecOutput, ExecError> {
            if args[0] == "wait" || args[0] == "logs" {
                self.0.fetch_add(1, Ordering::SeqCst);
                let _live = Live(self.0.clone());
                std::future::pending::<()>().await;
            }
            Ok(ExecOutput::default())
        }
    }
    /// A provisioner whose delivery never finishes.
    struct Stuck;
    impl Provisioner for Stuck {
        fn before(&self) -> BoxFuture<'_, Result<Prepared, String>> {
            Box::pin(async {
                Ok(Prepared::new(NoProvision::new().0, |_| {
                    Box::pin(async { std::future::pending::<RuntimeResult>().await })
                }))
            })
        }
    }
    let exec = Hanging::default();
    let ws = tempfile::tempdir().unwrap();
    let rt = ComposeRuntime::new(ComposeRuntimeOptions {
        compose: ComposeBuilderOptions {
            exec: exec.clone(),
            files: common::shipped(ws.path()),
            data_dir: ws.path().to_path_buf().join("data"),
            version: "0.0.0-test".into(),
            env: BTreeMap::new(),
            on_path: Some(Box::new(|n, _| n == "docker")),
            observe: NoGpu,
            gpu: None,
        },
        manifest: None,
        provision: Arc::new(Stuck),
        warn: Some(Arc::new(|_| {})),
    });
    let cancelled =
        tokio::time::timeout(std::time::Duration::from_millis(300), rt.consolidate()).await;
    assert!(
        cancelled.is_err(),
        "the delivery never finishes, so the action is cancelled"
    );
    assert_eq!(
        exec.0.load(Ordering::SeqCst),
        2,
        "wait and logs had started before the delivery"
    );
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(
        exec.0.load(Ordering::SeqCst),
        0,
        "dropping the action ended both"
    );
}
