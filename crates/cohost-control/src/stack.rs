//! Whole-stack actions and the Compose status probe, shared by the dashboard and `cohostctl` (CTRL-STACK-*). Every command is a fixed
//! argv run without a shell; nothing a caller passes reaches one (CTRL-STACK-009). This module holds the status probe, the restart
//! counts and isolation overrides, stop-all, restart-all and the stack state; launch, rebuild and consolidate follow with the runtime.

use crate::compose::{ComposeBuilder, ComposeBuilderOptions, StackReader};
use crate::controller::{
    ActionOptions, Audit, ControlResult, GroupResetter, Runtime, ServiceController,
};
use crate::exec::{Exec, ExecError, ExecOptions};
use crate::manifest::{ServiceDef, service_manifest};
use crate::util::{js_trim, slice_utf16};
use cohost_config::pipeline::override_path;
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

/// One container of the Compose project, as `docker compose ps` reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerStatus {
    pub service: String,
    pub status: String,
    /// The container ID Compose reports, so a caller can tell a recreated container from the one before it.
    pub id: Option<String>,
    pub health: Option<String>,
    pub exit_code: Option<i64>,
    /// Compose's restart count for the container, when `status_with_restarts` read it.
    pub restart_count: Option<u64>,
    /// The isolation overrides the container was started with (`COHOST_ISOLATION`: names of the manifest with non-empty values), an
    /// empty map when it sets none; `None` where `status_with_restarts` could not read them.
    pub overrides: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerState {
    pub ok: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackStatus {
    pub docker: DockerState,
    pub services: Vec<ContainerStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackActionKind {
    Launch,
    Rebuild,
    Stop,
    Restart,
    Consolidate,
}

impl StackActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            StackActionKind::Launch => "launch",
            StackActionKind::Rebuild => "rebuild",
            StackActionKind::Stop => "stop",
            StackActionKind::Restart => "restart",
            StackActionKind::Consolidate => "consolidate",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackState {
    DockerUnavailable,
    Stopping,
    Starting,
    Down,
    Up,
    Degraded,
}

impl StackState {
    pub fn as_str(self) -> &'static str {
        match self {
            StackState::DockerUnavailable => "docker-unavailable",
            StackState::Stopping => "stopping",
            StackState::Starting => "starting",
            StackState::Down => "down",
            StackState::Up => "up",
            StackState::Degraded => "degraded",
        }
    }
}

/// The stack action that is running, if any, when a state is derived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunningAction {
    Launch,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartOutcome {
    pub id: String,
    pub ok: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StackResult {
    pub ok: bool,
    pub detail: Option<String>,
    /// The last status the action saw (launch, restart-all).
    pub services: Option<Vec<ContainerStatus>>,
    /// Per-unit outcomes of restart-all, in manifest order.
    pub restarts: Vec<RestartOutcome>,
}

/// Containers that run to completion; they are never waited for and never count as down or degraded.
pub const ONE_SHOTS: [&str; 3] = ["models", "consolidate", "reembed"];

pub const STATUS_TIMEOUT_MS: u64 = 10_000;
pub const STOP_TIMEOUT_MS: u64 = 300_000;

/// One line per container: Compose service, restart count and the environment as a JSON array of `NAME=value` entries.
pub const INSPECT_FORMAT: &str = "{{index .Config.Labels \"com.docker.compose.service\"}} {{.RestartCount}} {{json .Config.Env}}";

pub(crate) fn is_container_id(s: &str) -> bool {
    (12..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The isolation overrides in one container's environment (a JSON array of `NAME=value`): the `COHOST_ISOLATION` entry's object kept
/// to the names of the manifest's overrides that have a non-empty string value, empty when the entry is absent or empty (the usual
/// case), `None` when the environment or the entry is not what it should be. Every other entry is dropped here and never returned or
/// logged.
// @spec CTRL-STACK-016
pub fn isolation_of(env_json: &str) -> Option<BTreeMap<String, String>> {
    let env: Value = serde_json::from_str(env_json).ok()?;
    if env.is_null() {
        return Some(BTreeMap::new());
    }
    let list = env.as_array()?;
    let prefix = "COHOST_ISOLATION=";
    let text = list
        .iter()
        .filter_map(Value::as_str)
        .find_map(|e| e.strip_prefix(prefix))
        .map(js_trim);
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        return Some(BTreeMap::new());
    };
    let value: Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    Some(
        object
            .iter()
            .filter(|(name, _)| override_path(name).is_some())
            .filter_map(|(name, v)| {
                v.as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| (name.clone(), s.to_string()))
            })
            .collect(),
    )
}

fn is_long_running(c: &ContainerStatus) -> bool {
    !ONE_SHOTS.contains(&c.service.as_str())
}

pub fn is_ready(c: &ContainerStatus) -> bool {
    c.status == "running" && c.health.as_deref().is_none_or(|h| h == "healthy")
}

/// Parses `docker compose ps --format json`: a JSON array, or one JSON object per line.
fn parse_ps(stdout: &str) -> Result<Vec<ContainerStatus>, String> {
    let text = js_trim(stdout);
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let unexpected = || "unexpected output from docker compose ps".to_string();
    let rows: Vec<Value> = if text.starts_with('[') {
        match serde_json::from_str::<Value>(text).map_err(|e| e.to_string())? {
            Value::Array(a) => a,
            _ => return Err(unexpected()),
        }
    } else {
        text.split('\n')
            .filter(|l| !js_trim(l).is_empty())
            .map(|l| serde_json::from_str::<Value>(l).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?
    };
    rows.iter()
        .map(|r| {
            let (Some(service), Some(state)) = (r["Service"].as_str(), r["State"].as_str()) else {
                return Err(unexpected());
            };
            let non_empty = |k: &str| r[k].as_str().filter(|s| !s.is_empty()).map(String::from);
            Ok(ContainerStatus {
                service: service.into(),
                status: state.into(),
                id: non_empty("ID"),
                health: non_empty("Health"),
                exit_code: if state == "exited" {
                    exit_code(&r["ExitCode"])
                } else {
                    None
                },
                ..Default::default()
            })
        })
        .collect()
}

/// The one stack state a status and the running action (if any) add up to. Pure, so the dashboard and `cohostctl launch` share the
/// readiness test.
// @spec CTRL-STACK-011
pub fn stack_state(status: &StackStatus, running: Option<RunningAction>) -> StackState {
    if !status.docker.ok {
        return StackState::DockerUnavailable;
    }
    match running {
        Some(RunningAction::Stop) => return StackState::Stopping,
        Some(RunningAction::Launch) => return StackState::Starting,
        None => {}
    }
    let long: Vec<_> = status
        .services
        .iter()
        .filter(|c| is_long_running(c))
        .collect();
    if !long.iter().any(|c| c.status == "running") {
        return StackState::Down;
    }
    let not_ready: Vec<_> = long.iter().filter(|c| !is_ready(c)).collect();
    if not_ready.is_empty() {
        StackState::Up
    } else if not_ready
        .iter()
        .all(|c| c.status == "running" && c.health.as_deref() == Some("starting"))
    {
        StackState::Starting
    } else {
        StackState::Degraded
    }
}

/// The detail of a failed exec: trimmed stderr, else the error message, cut to 500 characters (UTF-16 units).
pub fn exec_detail(e: &ExecError) -> String {
    let stderr = js_trim(&e.stderr);
    slice_utf16(
        if stderr.is_empty() {
            &e.message
        } else {
            stderr
        },
        500,
    )
}

/// What `restart_all` calls for each running application unit; `ServiceController` is the one implementation.
pub trait RestartUnit {
    fn restart_unit(&self, id: &str) -> impl Future<Output = ControlResult> + Send;
}

impl<R: Runtime + Sync, G: GroupResetter + Sync, A: Audit + Sync> RestartUnit
    for ServiceController<R, G, A>
{
    async fn restart_unit(&self, id: &str) -> ControlResult {
        self.restart(id, ActionOptions::default()).await
    }
}

type OnPhase = Arc<dyn Fn(StackActionKind, &str) + Send + Sync>;

pub struct StackControllerOptions<E, S> {
    pub compose: ComposeBuilderOptions<E, S>,
    /// A manifest other than the service manifest (tests only).
    pub manifest: Option<Vec<ServiceDef>>,
    pub on_phase: Option<OnPhase>,
}

// @spec CTRL-STACK-001, CTRL-STACK-009, CTRL-STACK-010
pub struct StackController<E, S> {
    exec: E,
    cwd: std::path::PathBuf,
    builder: ComposeBuilder<E, S>,
    manifest: Vec<ServiceDef>,
    on_phase: Option<OnPhase>,
}

/// A failed command's detail.
struct Failed {
    detail: String,
}

impl<E: Exec + Clone, S: StackReader> StackController<E, S> {
    pub fn new(o: StackControllerOptions<E, S>) -> Self {
        let exec = o.compose.exec.clone();
        let cwd = o.compose.cwd.clone();
        Self {
            exec,
            cwd,
            builder: ComposeBuilder::new(o.compose),
            manifest: o.manifest.unwrap_or_else(|| service_manifest().to_vec()),
            on_phase: o.on_phase,
        }
    }

    fn phase(&self, kind: StackActionKind, phase: &str) {
        if let Some(f) = &self.on_phase {
            f(kind, phase);
        }
    }

    /// Runs one observe-scope Compose command built by the argv builder. `COHOST_ISOLATION` is the empty string on every one
    /// (CTRL-STACK-017): the stack controller never carries a preset.
    // @spec CTRL-STACK-017, CTRL-STACK-031
    async fn compose(&self, args: &[&str], timeout_ms: u64) -> Result<String, Failed> {
        let cmd = self
            .builder
            .observe(args)
            .await
            .map_err(|detail| Failed { detail })?;
        let opts = ExecOptions {
            env: cmd.env,
            cwd: self.cwd.clone(),
            timeout_ms: Some(timeout_ms),
            ..Default::default()
        };
        match self.exec.exec(&cmd.bin, &cmd.args, &opts).await {
            Ok(o) => Ok(o.stdout),
            Err(e) => Err(Failed {
                detail: exec_detail(&e),
            }),
        }
    }

    // @spec CTRL-STACK-008
    pub async fn status(&self) -> StackStatus {
        match self
            .compose(&["ps", "--all", "--format", "json"], STATUS_TIMEOUT_MS)
            .await
        {
            Err(f) => StackStatus {
                docker: DockerState {
                    ok: false,
                    detail: Some(f.detail),
                },
                services: vec![],
            },
            Ok(stdout) => match parse_ps(&stdout) {
                Ok(services) => StackStatus {
                    docker: DockerState {
                        ok: true,
                        detail: None,
                    },
                    services,
                },
                Err(e) => StackStatus {
                    docker: DockerState {
                        ok: false,
                        detail: Some(slice_utf16(
                            &format!("cannot read docker compose ps output: {e}"),
                            500,
                        )),
                    },
                    services: vec![],
                },
            },
        }
    }

    /// `status` plus each container's Compose restart count and isolation overrides, read with two more fixed commands (`ps -q`, then
    /// one `docker inspect` over the ids it printed). A failure of either leaves the status as `status` returned it. The inspect
    /// output holds every container's whole environment, tokens included: only the isolation data is kept from it.
    // @spec CTRL-STACK-014, CTRL-STACK-016
    pub async fn status_with_restarts(&self) -> StackStatus {
        let st = self.status().await;
        if !st.docker.ok {
            return st;
        }
        let Ok(ids) = self
            .compose(&["ps", "--all", "-q"], STATUS_TIMEOUT_MS)
            .await
        else {
            return st;
        };
        let list: Vec<String> = ids
            .split('\n')
            .map(js_trim)
            .filter(|l| is_container_id(l))
            .map(String::from)
            .collect();
        if list.is_empty() {
            return st;
        }
        let Ok(docker) = self.builder.docker().await else {
            return st;
        };
        let mut args: Vec<String> = ["inspect", "--format", INSPECT_FORMAT]
            .map(String::from)
            .to_vec();
        args.extend(list);
        let opts = ExecOptions {
            env: docker.env,
            cwd: self.cwd.clone(),
            timeout_ms: Some(STATUS_TIMEOUT_MS),
            ..Default::default()
        };
        let Ok(output) = self.exec.exec(&docker.bin, &args, &opts).await else {
            return st;
        };
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        let mut overrides: BTreeMap<String, Option<BTreeMap<String, String>>> = BTreeMap::new();
        for line in output.stdout.split('\n') {
            let Some((service, count, env)) = inspect_line(js_trim(line)) else {
                continue;
            };
            let c = counts.entry(service.to_string()).or_insert(0);
            *c = (*c).max(count);
            let iso = isolation_of(env);
            let prior = overrides.get(service).cloned().flatten();
            let merged = match iso {
                None => prior,
                Some(i) => {
                    let mut m = prior.unwrap_or_default();
                    m.extend(i);
                    Some(m)
                }
            };
            overrides.insert(service.to_string(), merged);
        }
        StackStatus {
            docker: st.docker,
            services: st
                .services
                .into_iter()
                .map(|c| match counts.get(&c.service) {
                    Some(n) => {
                        let found = overrides.get(&c.service).cloned().flatten();
                        ContainerStatus {
                            restart_count: Some(*n),
                            overrides: found,
                            ..c
                        }
                    }
                    None => c,
                })
                .collect(),
        }
    }

    // @spec CTRL-STACK-006
    pub async fn stop_all(&self) -> StackResult {
        self.phase(StackActionKind::Stop, "stopping");
        match self.compose(&["stop"], STOP_TIMEOUT_MS).await {
            Ok(_) => StackResult {
                ok: true,
                ..Default::default()
            },
            Err(f) => StackResult {
                ok: false,
                detail: Some(f.detail),
                ..Default::default()
            },
        }
    }

    /// Restarts, in manifest order, every application unit whose container the status shows `running`, each through the controller in
    /// its default mode and not isolated, so each is guarded and audited like a single restart. A failed restart does not stop the
    /// rest; the result is `ok` only when every restart succeeded.
    // @spec CTRL-STACK-007
    pub async fn restart_all<C: RestartUnit>(&self, controller: &C) -> StackResult {
        let st = self.status().await;
        if !st.docker.ok {
            return StackResult {
                ok: false,
                detail: Some(
                    st.docker
                        .detail
                        .unwrap_or_else(|| "docker unavailable".into()),
                ),
                ..Default::default()
            };
        }
        let running: Vec<&str> = st
            .services
            .iter()
            .filter(|c| c.status == "running")
            .map(|c| c.service.as_str())
            .collect();
        let mut restarts = Vec::new();
        for def in &self.manifest {
            if def.pnpm_filter.is_none() || !running.contains(&def.compose_name) {
                continue;
            }
            self.phase(StackActionKind::Restart, &format!("restarting {}", def.id));
            let r = controller.restart_unit(def.id).await;
            restarts.push(RestartOutcome {
                id: def.id.to_string(),
                ok: r.ok,
                detail: r.detail.filter(|d| !d.is_empty()),
            });
        }
        if restarts.is_empty() {
            return StackResult {
                ok: false,
                detail: Some("no application service is running".into()),
                services: Some(st.services),
                restarts,
            };
        }
        let failed: Vec<String> = restarts
            .iter()
            .filter(|x| !x.ok)
            .map(|x| {
                format!(
                    "{}{}",
                    x.id,
                    x.detail
                        .as_ref()
                        .map(|d| format!(": {d}"))
                        .unwrap_or_else(|| " failed".into())
                )
            })
            .collect();
        StackResult {
            ok: failed.is_empty(),
            detail: (!failed.is_empty()).then(|| failed.join("; ")),
            services: Some(st.services),
            restarts,
        }
    }
}

/// `<service> <count> <env json>` of one `docker inspect --format` line.
fn inspect_line(line: &str) -> Option<(&str, u64, &str)> {
    let (service, rest) = line.split_once(' ')?;
    let (count, env) = rest.split_once(' ')?;
    if service.is_empty()
        || env.is_empty()
        || count.is_empty()
        || !count.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((service, count.parse().unwrap_or(u64::MAX), env))
}

/// An exit code: any JSON number that is a whole number, as JavaScript's `typeof === "number"` accepts `1` and `1.0` alike.
fn exit_code(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| {
        v.as_f64()
            .filter(|f| f.is_finite() && f.fract() == 0.0)
            .map(|f| f as i64)
    })
}
