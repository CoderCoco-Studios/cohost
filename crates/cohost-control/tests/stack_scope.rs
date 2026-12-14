//! What the stack controller's commands carry whatever the store and the shell hold: the empty isolation preset on every Compose
//! process (CTRL-STACK-017), the stop of the project while the settings store cannot be used (CTRL-GATE-002), and no lifecycle lock
//! of the controllers' own (CTRL-LOCK-004).
mod common;
use cohost_control::compose::{
    COMPOSE_PROFILES, ComposeBuilderOptions, Gpu, STACK_DEFAULTS, StackReader, StackSettings,
};
use cohost_control::controller::{
    ActionOptions, Audit, ControllerOptions, GroupResetter, LifecycleRecord, Runtime,
    RuntimeResult, ServiceController, StartOptions,
};
use cohost_control::lock::{Acquire, LifecycleLock, LockOptions};
use cohost_control::provision::NoProvision;
use cohost_control::runtime::ComposeRuntimeOptions;
use cohost_control::stack::{StackController, StackControllerOptions};
use common::{ScriptExec, out};
use std::sync::Arc;

/// The observe-scope read of the `stack` section: the settings, or `None` for a store that cannot be used.
#[derive(Clone)]
struct Reader(Option<StackSettings>);
impl StackReader for Reader {
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        Ok(self.0.clone())
    }
}

fn no_gpu() -> StackSettings {
    StackSettings {
        gpu: Gpu::Off,
        ..STACK_DEFAULTS
    }
}

struct H {
    stack: StackController<ScriptExec, Reader>,
    exec: ScriptExec,
    cwd: tempfile::TempDir,
}

/// A stack controller over a Docker that answers every command with no output; `programs` are the executables on `PATH`.
fn harness(reader: Reader, env: &[(&str, &str)], programs: &'static [&'static str]) -> H {
    let exec = ScriptExec::new(|_, args| {
        if args.iter().any(|a| a == "ps") {
            out("[]")
        } else {
            out("")
        }
    });
    let cwd = tempfile::tempdir().unwrap();
    let stack = StackController::new(StackControllerOptions {
        runtime: ComposeRuntimeOptions {
            compose: ComposeBuilderOptions {
                exec: exec.clone(),
                files: common::shipped(cwd.path()),
                data_dir: cwd.path().to_path_buf().join("data"),
                version: "0.0.0-test".into(),
                env: env
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                on_path: Some(Box::new(move |n, _| programs.contains(&n))),
                observe: reader,
                gpu: None,
            },
            manifest: None,
            provision: Arc::new(NoProvision::new()),
            warn: Some(Arc::new(|_| {})),
        },
        on_phase: None,
        on_output: None,
        clock: None,
    });
    H { stack, exec, cwd }
}

fn compose_runs(h: &H) -> Vec<common::Run> {
    h.exec
        .runs()
        .into_iter()
        .filter(|r| r.args.first().map(String::as_str) == Some("compose"))
        .collect()
}

// @spec CTRL-STACK-017
#[tokio::test]
async fn every_compose_process_of_the_stack_controller_gets_an_empty_isolation_preset_whatever_the_shell_exported()
 {
    let shell = [
        ("BASE", "1"),
        ("COHOST_ISOLATION", "{\"LLM_PROVIDER\":\"mock\"}"),
    ];
    let h = harness(Reader(Some(no_gpu())), &shell, &["docker"]);
    h.stack.status().await;
    h.stack.status_with_restarts().await;
    assert!(h.stack.stop_all().await.ok);
    let runs = compose_runs(&h);
    assert!(runs.len() >= 3, "{runs:?}");
    for r in &runs {
        assert_eq!(
            r.env.get("COHOST_ISOLATION").map(String::as_str),
            Some(""),
            "{:?}",
            r.args
        );
        assert_eq!(r.env.get("BASE").map(String::as_str), Some("1"));
        assert!(!r.env.contains_key("WSLENV"), "a Linux docker needs none");
    }

    // A Windows docker.exe seen from WSL2 receives the empty value: the name is listed in WSLENV though the value is empty.
    let exe = harness(Reader(Some(no_gpu())), &shell, &["docker.exe"]);
    assert!(exe.stack.stop_all().await.ok);
    let stop = compose_runs(&exe).pop().unwrap();
    assert_eq!(stop.file, "docker.exe");
    assert_eq!(stop.env["COHOST_ISOLATION"], "");
    assert!(
        stop.env["WSLENV"]
            .split(':')
            .any(|n| n == "COHOST_ISOLATION"),
        "{}",
        stop.env["WSLENV"]
    );
}

// @spec CTRL-GATE-002, CTRL-STACK-035
#[tokio::test]
async fn stop_all_runs_the_stop_of_the_project_while_the_settings_store_cannot_be_used() {
    // The store cannot be used: the observe read gives no settings, so every default applies (every profile, the `auto` executable).
    let h = harness(Reader(None), &[("BASE", "1")], &["docker.exe"]);
    let r = h.stack.stop_all().await;
    assert_eq!((r.ok, r.detail), (true, None));
    let stop = compose_runs(&h).pop().unwrap();
    assert_eq!(stop.file, "docker.exe", "auto finds the one on PATH");
    let mut want: Vec<String> = ["compose", "-f", "docker-compose.yml"]
        .map(String::from)
        .to_vec();
    for p in COMPOSE_PROFILES {
        want.extend(["--profile".to_string(), p.to_string()]);
    }
    want.push("stop".into());
    // Under `auto` the GPU overlay follows the detection, which finds no nvidia runtime here.
    assert_eq!(stop.args, want);
    assert_eq!(stop.timeout_ms, Some(300_000));
    let runtime = common::runtime_of(&h.cwd.path().join("data"));
    assert_eq!(stop.cwd, runtime);
    // Only the runtime copy was written in the data folder: the read writes nothing and the stop needs no projection.
    let written: Vec<_> = std::fs::read_dir(h.cwd.path().join("data"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(written, ["runtime"]);
}

#[derive(Clone)]
struct Quiet;
impl Runtime for Quiet {
    async fn start(&self, _id: &str, _o: &StartOptions) -> RuntimeResult {
        RuntimeResult::ok()
    }
    async fn stop(&self, _id: &str) -> RuntimeResult {
        RuntimeResult::ok()
    }
    async fn restart(&self, _id: &str, _o: &StartOptions) -> RuntimeResult {
        RuntimeResult::ok()
    }
}
impl GroupResetter for Quiet {
    async fn reset_group(&self, _group: &str) -> Result<(), String> {
        Ok(())
    }
}
impl Audit for Quiet {
    async fn record(&self, _rec: &LifecycleRecord) -> Result<(), String> {
        Ok(())
    }
}

// @spec CTRL-LOCK-004
#[tokio::test]
async fn the_controllers_take_no_lifecycle_lock_of_their_own() {
    let h = harness(Reader(Some(no_gpu())), &[], &["docker"]);
    let data = h.cwd.path().join("data");
    let file = data.join("control.lock");
    let services = ServiceController::new(ControllerOptions {
        runtime: Quiet,
        groups: Quiet,
        audit: Some(Quiet),
        by: "dashboard".into(),
        advanced: false,
        manifest: None,
    });

    // With no holder: an action of each controller leaves no lock file behind and creates none while it runs.
    assert!(h.stack.stop_all().await.ok);
    assert!(services.stop("voice").await.ok);
    assert!(services.restart("voice", ActionOptions::default()).await.ok);
    assert!(!file.exists());

    // While the caller holds the lock for an action made of several controller calls, each call runs: none asks for the lock again.
    let lock = LifecycleLock::new(LockOptions {
        by: "dashboard".into(),
        dir: data.clone(),
        pid: None,
        alive: None,
        now: None,
    });
    let Ok(Acquire::Acquired(guard)) = lock.try_acquire("restart-all") else {
        panic!("the lock is free")
    };
    let held = std::fs::read_to_string(&file).unwrap();
    assert!(h.stack.stop_all().await.ok);
    assert!(services.stop("voice").await.ok);
    assert!(services.start("voice", ActionOptions::default()).await.ok);
    h.stack.status().await;
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        held,
        "the holder is still the caller"
    );
    guard.release();
    assert!(!file.exists());
}
