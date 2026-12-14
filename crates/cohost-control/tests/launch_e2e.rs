//! End to end against a real Docker daemon (CTRL-STACK-015): `StackController::launch` and `stop_all` on a minimal Compose project,
//! one health-checked container on a pulled image, so the test builds none. The project is private to the test and removed when the
//! test ends, however it ends, and the projects of earlier runs killed before that are removed first. The test is ignored, so
//! `cargo test --workspace` starts no container; the `test:launch` task runs it, and it skips where Docker is not usable.
mod common;
use cohost_control::compose::{ComposeBuilderOptions, DockerSetting};
use cohost_control::docker::{DockerBin, on_path_default, resolve_docker_bin};
use cohost_control::exec::{Exec, ExecOptions};
use cohost_control::process::ProcessExec;
use cohost_control::provision::NoProvision;
use cohost_control::runtime::ComposeRuntimeOptions;
use cohost_control::stack::{StackController, StackControllerOptions};
use common::NoGpu;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const PROJECT_PREFIX: &str = "cohost-e2e-";
const DOWN: [&str; 4] = ["compose", "down", "-v", "--remove-orphans"];

/// The process environment without the variables that would point Compose at another project.
fn environment() -> BTreeMap<String, String> {
    std::env::vars()
        .filter(|(k, _)| {
            ![
                "COMPOSE_FILE",
                "COMPOSE_PROFILES",
                "COMPOSE_PROJECT_NAME",
                "COMPOSE_ENV_FILES",
            ]
            .contains(&k.as_str())
        })
        .collect()
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

fn options(env: &BTreeMap<String, String>, cwd: &Path, timeout_ms: u64) -> ExecOptions {
    ExecOptions {
        env: env.clone(),
        cwd: cwd.to_path_buf(),
        timeout_ms: Some(timeout_ms),
        ..Default::default()
    }
}

/// The Docker executable, or why the test cannot run here: none on the path, no Compose plugin, or no daemon answering.
async fn docker_usable(env: &BTreeMap<String, String>) -> Result<String, String> {
    let bin = match resolve_docker_bin(DockerSetting::Auto, env, on_path_default) {
        DockerBin::Found(bin) => bin,
        DockerBin::Missing(detail) => return Err(detail),
    };
    let opts = options(env, &std::env::temp_dir(), 15_000);
    let exec = ProcessExec::default();
    if exec
        .exec(&bin, &strings(&["compose", "version"]), &opts)
        .await
        .is_err()
    {
        return Err("docker compose is not available".into());
    }
    if exec.exec(&bin, &strings(&["info"]), &opts).await.is_err() {
        return Err("no reachable Docker daemon".into());
    }
    Ok(bin)
}

/// The process id in a test project's name (`cohost-e2e-<pid>-<time>`); `None` for any other name.
fn project_pid(name: &str) -> Option<i32> {
    let (pid, time) = name.strip_prefix(PROJECT_PREFIX)?.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(pid) && digits(time))
        .then(|| pid.parse().ok())
        .flatten()
}

/// Whether the process `pid` is running here; one of another user counts as running.
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 delivers nothing; the call only reports whether the process exists.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// The test projects of earlier runs whose process has gone, read from the Compose project label of every container.
async fn stray_projects(bin: &str, env: &BTreeMap<String, String>) -> Vec<String> {
    let args = strings(&[
        "ps",
        "-a",
        "--format",
        "{{.Label \"com.docker.compose.project\"}}",
    ]);
    let listed = ProcessExec::default()
        .exec(bin, &args, &options(env, &std::env::temp_dir(), 30_000))
        .await
        .map(|o| o.stdout)
        .unwrap_or_default();
    let names: BTreeSet<&str> = listed.lines().map(str::trim).collect();
    names
        .into_iter()
        .filter(|n| project_pid(n).is_some_and(|pid| !alive(pid)))
        .map(String::from)
        .collect()
}

/// Removes the test's project (containers, networks, volumes) and its directory when dropped: on a pass, a failure or a panic.
struct Project {
    bin: String,
    env: BTreeMap<String, String>,
    dir: PathBuf,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::process::Command::new(&self.bin)
            .args(DOWN)
            .current_dir(&self.dir)
            .env_clear()
            .envs(&self.env)
            .output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn compose_file(project: &str) -> String {
    format!(
        "name: {project}
services:
  probe:
    image: redis:8.10.3-alpine
    healthcheck:
      test: [\"CMD\", \"redis-cli\", \"ping\"]
      interval: 1s
      timeout: 3s
      retries: 30
"
    )
}

// @spec CTRL-STACK-015
#[tokio::test]
#[ignore = "starts a container: run by `mise run test:launch`"]
async fn launch_brings_a_health_checked_container_to_running_and_healthy_and_stop_all_stops_it() {
    let env = environment();
    let bin = match docker_usable(&env).await {
        Ok(bin) => bin,
        Err(why) => {
            eprintln!("skipped: {why}");
            return;
        }
    };

    for stray in stray_projects(&bin, &env).await {
        let args = strings(&["compose", "-p", &stray, "down", "-v", "--remove-orphans"]);
        let _ = ProcessExec::default()
            .exec(&bin, &args, &options(&env, &std::env::temp_dir(), 120_000))
            .await;
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let project = format!("{PROJECT_PREFIX}{}-{now}", std::process::id());
    assert_eq!(
        project_pid(&project),
        Some(std::process::id() as i32),
        "a later run recognises this project"
    );
    let dir = std::env::temp_dir().join(&project);
    std::fs::create_dir(&dir).unwrap();
    let cleanup = Project {
        bin: bin.clone(),
        env: env.clone(),
        dir: dir.clone(),
    };
    std::fs::write(dir.join("docker-compose.yml"), compose_file(&project)).unwrap();

    let stack = StackController::new(StackControllerOptions {
        runtime: ComposeRuntimeOptions {
            compose: ComposeBuilderOptions {
                exec: ProcessExec::default(),
                // The checkout layout over the one-container project: the overlay and the container files are stubs it never uses.
                files: common::checkout(&dir),
                data_dir: dir.clone().join("data"),
                version: "0.0.0-test".into(),
                env: env.clone(),
                on_path: None,
                observe: NoGpu,
                gpu: None,
            },
            manifest: None,
            provision: Arc::new(NoProvision::new()),
            warn: None,
        },
        on_phase: None,
        on_output: None,
        clock: None,
    });

    let run = async {
        let launched = stack.launch().await;
        assert!(launched.ok, "launch: {:?}", launched.detail);
        let services = launched.services.unwrap_or_default();
        let probe = services
            .iter()
            .find(|c| c.service == "probe")
            .expect("the launch result lists the probe container");
        assert_eq!(probe.status, "running");
        assert_eq!(probe.health.as_deref(), Some("healthy"));

        let stopped = stack.stop_all().await;
        assert!(stopped.ok, "stop_all: {:?}", stopped.detail);
        let after = stack.status_with_restarts().await;
        assert!(after.docker.ok, "status: {:?}", after.docker.detail);
        let probe = after
            .services
            .iter()
            .find(|c| c.service == "probe")
            .expect("the stopped container is still listed");
        assert_eq!(probe.status, "exited");
        assert_eq!(probe.restart_count, Some(0));
    };
    let finished = tokio::time::timeout(Duration::from_secs(240), run).await;
    drop(cleanup);
    assert!(finished.is_ok(), "the test did not finish in 240 s");
}
