//! Whole-stack actions and the Compose status probe, run by the dashboard server (CTRL-STACK-*). Every command is a fixed
//! argv run without a shell; nothing a caller passes reaches one (CTRL-STACK-009). This module holds the status probe, the restart
//! counts and isolation overrides, launch, rebuild, the one-shots (consolidate, reembed, reflect), stop-all, restart-all and the stack
//! state.

use crate::build_events::{BuildEvent, decode_build_line};
use crate::compose::{OPTIONAL_SERVICES, StackReader, StartPlan};
use crate::controller::{
    ActionOptions, Audit, ControlResult, GroupResetter, Runtime, RuntimeResult, ServiceController,
};
use crate::exec::{Exec, ExecError, ExecOptions, OnOutput, OutputStream};
use crate::lines::{LineSplitter, SplitLine};
use crate::logs_dir::ensure_mounted_dirs;
use crate::manifest::{ServiceDef, service_manifest};
use crate::provision::BoxFuture;
use crate::runtime::{ComposeRuntime, ComposeRuntimeOptions};
use crate::util::{js_trim, slice_utf16};
use cohost_config::pipeline::override_path;
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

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
    /// The cohost version the container's image carries (its `dev.codercoco.cohost.version` label), when `status_with_restarts` read
    /// one (CTRL-STACK-067).
    pub version: Option<String>,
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
    Reembed,
    Reflect,
}

impl StackActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            StackActionKind::Launch => "launch",
            StackActionKind::Rebuild => "rebuild",
            StackActionKind::Stop => "stop",
            StackActionKind::Restart => "restart",
            StackActionKind::Consolidate => "consolidate",
            StackActionKind::Reembed => "reembed",
            StackActionKind::Reflect => "reflect",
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
// @spec CTRL-STACK-060
pub const ONE_SHOTS: [&str; 4] = ["models", "consolidate", "reembed", "reflect"];

pub const LAUNCH_TIMEOUT_MS: u64 = 30 * 60_000;
/// The limit of an install's image pull (CTRL-STACK-065): a first install downloads several gigabytes.
pub const PULL_TIMEOUT_MS: u64 = 6 * 60 * 60_000;
pub const READY_TIMEOUT_MS: u64 = 180_000;
pub const POLL_INTERVAL_MS: u64 = 2000;
pub const REMOVE_TIMEOUT_MS: u64 = 120_000;
pub const STATUS_TIMEOUT_MS: u64 = 10_000;
pub const STOP_TIMEOUT_MS: u64 = 300_000;

/// The image label that names the cohost version an image was built for (deployment DEPLOY-IMG-016, DEPLOY-COMPOSE-045).
pub const VERSION_LABEL: &str = "dev.codercoco.cohost.version";

/// One line per container: Compose service, restart count, the version label as a JSON string (empty when the image has none) and
/// the environment as a JSON array of `NAME=value` entries.
pub const INSPECT_FORMAT: &str = "{{index .Config.Labels \"com.docker.compose.service\"}} {{.RestartCount}} {{json (index .Config.Labels \"dev.codercoco.cohost.version\")}} {{json .Config.Env}}";

/// The detail of a pull its timeout ended (CTRL-STACK-065).
pub const PULL_TIMEOUT_DETAIL: &str = "the images did not finish downloading in 6 hours; press Launch again and the download carries on from the layers it already has";

/// The port in `text` when it is Docker saying a host port is taken: `Bind for <address>:<port> failed: port is already allocated`
/// or `<address>:<port>: bind: address already in use`.
fn taken_port(text: &str) -> Option<&str> {
    let digits_before = |end: usize| {
        let head = &text[..end];
        let start = head
            .rfind(|c: char| !c.is_ascii_digit())
            .map_or(0, |i| i + 1);
        (start < end && head[..start].ends_with(':')).then(|| &head[start..end])
    };
    let allocated = text
        .find(" failed: port is already allocated")
        .filter(|end| text[..*end].contains("Bind for "));
    let in_use = text.find(": bind: address already in use");
    match (allocated, in_use) {
        (Some(a), Some(b)) => digits_before(a.min(b)),
        (Some(end), None) | (None, Some(end)) => digits_before(end),
        (None, None) => None,
    }
}

/// `detail` led by the port and what to do when it says a host port is taken (CTRL-STACK-072); otherwise `detail` as it is.
// @spec CTRL-STACK-072
fn taken_port_detail(detail: &str) -> String {
    match taken_port(detail) {
        Some(port) => format!(
            "port {port} on this machine is already in use, so a cohost container cannot start; stop the program that uses it and press Launch again. Docker said: {detail}"
        ),
        None => detail.to_string(),
    }
}

/// The `image inspect` format of CTRL-STACK-070: an image's id and the cohost version its label states.
pub const IMAGE_VERSION_FORMAT: &str =
    "{{.Id}} {{index .Config.Labels \"dev.codercoco.cohost.version\"}}";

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

/// The one stack state a status and the running action (if any) add up to. Pure, so every reader of the stack state shares the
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
type OnBuildOutput = Arc<dyn Fn(StackActionKind, &BuildEvent) + Send + Sync>;

/// The time a launch's readiness wait reads and waits on; the real one uses the system clock, a test supplies its own.
pub trait Clock {
    fn now_ms(&self) -> u64;
    fn sleep(&self, ms: u64) -> BoxFuture<'static, ()>;
}

struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }
    fn sleep(&self, ms: u64) -> BoxFuture<'static, ()> {
        Box::pin(tokio::time::sleep(std::time::Duration::from_millis(ms)))
    }
}

pub struct StackControllerOptions<E, S> {
    /// The runtime this controller drives: its Compose builder runs every command, its manifest names the units.
    pub runtime: ComposeRuntimeOptions<E, S>,
    pub on_phase: Option<OnPhase>,
    /// Each line the `up` of a launch or rebuild prints, decoded into a build event (CTRL-STACK-020, CTRL-STACK-039).
    pub on_output: Option<OnBuildOutput>,
    pub clock: Option<Arc<dyn Clock + Send + Sync>>,
}

// @spec CTRL-STACK-001, CTRL-STACK-009, CTRL-STACK-010
pub struct StackController<E, S> {
    exec: E,
    cwd: std::path::PathBuf,
    data_dir: std::path::PathBuf,
    runtime: ComposeRuntime<E, S>,
    manifest: Vec<ServiceDef>,
    on_phase: Option<OnPhase>,
    on_output: Option<OnBuildOutput>,
    clock: Arc<dyn Clock + Send + Sync>,
    warn: Arc<dyn Fn(&str) + Send + Sync>,
    hooks: Option<Arc<dyn StatusHooks>>,
}

/// What a caller wraps around the controller's own status reads, as a subclass of the TypeScript controller overrides `status` and
/// `statusWithRestarts` (CTRL-STACK-058). The launch's removal probe and the plain read inside `status_with_restarts` are no such read.
pub trait StatusHooks: Send + Sync {
    /// Runs one status read of the controller's own, `status` (the launch readiness wait's and a restart-all's included), and may
    /// serialise it and take its result.
    fn observed<'a>(&'a self, read: BoxFuture<'a, StackStatus>) -> BoxFuture<'a, StackStatus>;
    /// Runs one `status_with_restarts` read, whose plain status read inside it never goes through `observed`.
    fn exclusive<'a>(&'a self, read: BoxFuture<'a, StackStatus>) -> BoxFuture<'a, StackStatus>;
}

/// A failed command: the detail, and the exec error behind it when there was one.
struct Failed {
    detail: String,
    err: Option<Box<ExecError>>,
}

impl<E: Exec + Clone + Send + Sync + 'static, S: StackReader + Send + Sync> StackController<E, S> {
    pub fn new(o: StackControllerOptions<E, S>) -> Self {
        let exec = o.runtime.compose.exec.clone();
        let cwd = o.runtime.compose.runtime_dir();
        let data_dir = o.runtime.compose.data_dir.clone();
        let manifest = o
            .runtime
            .manifest
            .clone()
            .unwrap_or_else(|| service_manifest().to_vec());
        let warn: Arc<dyn Fn(&str) + Send + Sync> = o
            .runtime
            .warn
            .clone()
            .unwrap_or_else(|| Arc::new(crate::logs_dir::stderr_warn));
        Self {
            exec,
            cwd,
            data_dir,
            runtime: ComposeRuntime::new(o.runtime),
            manifest,
            on_phase: o.on_phase,
            on_output: o.on_output,
            clock: o.clock.unwrap_or_else(|| Arc::new(SystemClock)),
            warn,
            hooks: None,
        }
    }

    /// The controller with `hooks` around its status reads (CTRL-STACK-058).
    pub fn with_status_hooks(mut self, hooks: Arc<dyn StatusHooks>) -> Self {
        self.hooks = Some(hooks);
        self
    }

    fn phase(&self, kind: StackActionKind, phase: &str) {
        if let Some(f) = &self.on_phase {
            // A progress callback must not fail the action.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(kind, phase)));
        }
    }

    /// Runs one Compose command built by the argv builder: an observe-scope command, or a start-scope one from `plan`.
    /// `COHOST_ISOLATION` is the empty string on every one (CTRL-STACK-017): the stack controller never carries a preset.
    // @spec CTRL-STACK-017, CTRL-STACK-031
    async fn compose(
        &self,
        args: &[&str],
        timeout_ms: u64,
        plan: Option<&StartPlan>,
        on_output: Option<OnOutput>,
    ) -> Result<String, Failed> {
        let cmd = match plan {
            Some(p) => {
                self.runtime
                    .builder
                    .start(p, args, Default::default())
                    .await
            }
            None => self.runtime.builder.observe(args).await,
        }
        .map_err(|detail| Failed { detail, err: None })?;
        let opts = ExecOptions {
            env: cmd.env,
            cwd: self.cwd.clone(),
            timeout_ms: Some(timeout_ms),
            on_output,
            ..Default::default()
        };
        match self.exec.exec(&cmd.bin, &cmd.args, &opts).await {
            Ok(o) => Ok(o.stdout),
            Err(e) => Err(Failed {
                detail: exec_detail(&e),
                err: Some(Box::new(e)),
            }),
        }
    }

    // @spec CTRL-STACK-008, CTRL-STACK-058
    pub async fn status(&self) -> StackStatus {
        match &self.hooks {
            None => self.plain_status().await,
            Some(h) => h.observed(Box::pin(self.plain_status())).await,
        }
    }

    /// The status read itself; `status_with_restarts` reads it through here so the hooks' `observed` sees only the callers of `status`.
    async fn plain_status(&self) -> StackStatus {
        match self
            .compose(
                &["ps", "--all", "--format", "json"],
                STATUS_TIMEOUT_MS,
                None,
                None,
            )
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
    // @spec CTRL-STACK-014, CTRL-STACK-016, CTRL-STACK-058, CTRL-STACK-067
    pub async fn status_with_restarts(&self) -> StackStatus {
        match &self.hooks {
            None => self.read_with_restarts().await,
            Some(h) => h.exclusive(Box::pin(self.read_with_restarts())).await,
        }
    }

    async fn read_with_restarts(&self) -> StackStatus {
        let st = self.plain_status().await;
        if !st.docker.ok {
            return st;
        }
        let Ok(ids) = self
            .compose(&["ps", "--all", "-q"], STATUS_TIMEOUT_MS, None, None)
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
        let Ok(docker) = self.runtime.builder.docker().await else {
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
        let mut versions: BTreeMap<String, String> = BTreeMap::new();
        let mut overrides: BTreeMap<String, Option<BTreeMap<String, String>>> = BTreeMap::new();
        for line in output.stdout.split('\n') {
            let Some((service, count, version, env)) = inspect_line(js_trim(line)) else {
                continue;
            };
            if let Some(v) = version {
                versions.insert(service.to_string(), v);
            }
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
                            version: versions.get(&c.service).cloned(),
                            ..c
                        }
                    }
                    None => c,
                })
                .collect(),
        }
    }

    /// In a checkout the same as `launch`, reported under kind `rebuild`; in an install it pulls every image again and builds the
    /// engines (CTRL-STACK-066).
    // @spec CTRL-STACK-013, CTRL-STACK-066
    pub async fn rebuild(&self) -> StackResult {
        self.bring_up(StackActionKind::Rebuild).await
    }

    // @spec CTRL-STACK-002, CTRL-STACK-003, CTRL-STACK-004, CTRL-STACK-005, CTRL-STACK-018, CTRL-STACK-065
    pub async fn launch(&self) -> StackResult {
        self.bring_up(StackActionKind::Launch).await
    }

    /// Appends `<service> exited <code>` for each one-shot that exited non-zero.
    fn with_one_shot_warnings(
        &self,
        mut res: StackResult,
        services: &[ContainerStatus],
    ) -> StackResult {
        let warn: Vec<String> = services
            .iter()
            .filter(|c| {
                ONE_SHOTS.contains(&c.service.as_str())
                    && c.status == "exited"
                    && c.exit_code.is_some_and(|x| x != 0)
            })
            .map(|c| format!("{} exited {}", c.service, c.exit_code.unwrap_or_default()))
            .collect();
        if !warn.is_empty() {
            let mut parts: Vec<String> = res
                .detail
                .take()
                .into_iter()
                .filter(|d| !d.is_empty())
                .collect();
            parts.extend(warn);
            res.detail = Some(parts.join("; "));
        }
        res
    }

    /// Removes the containers of the optional services `plan` derives off (CTRL-STACK-034): the status probe, then, when one of them has a
    /// container, phase `removing` and `rm --stop --force <service>...` in manifest order as an observe-scope command, which keeps every
    /// volume. `None` when it went through (or there was nothing to remove), else the failure's detail.
    // @spec CTRL-STACK-034
    async fn remove_derived_off(&self, kind: StackActionKind, plan: &StartPlan) -> Option<String> {
        let off: Vec<&str> = OPTIONAL_SERVICES
            .iter()
            .map(|s| s.service)
            .filter(|s| plan.derivation.iter().any(|d| d.service == *s && !d.on))
            .collect();
        // The plain read: the removal probe is not one of the reads the hooks observe (CTRL-STACK-058).
        let st = self.plain_status().await;
        if !st.docker.ok {
            let names = if off.is_empty() {
                "none".to_string()
            } else {
                off.join(", ")
            };
            let why = st
                .docker
                .detail
                .unwrap_or_else(|| "docker unavailable".into());
            return Some(slice_utf16(
                &format!(
                    "cannot remove the containers of the services the settings turn off ({names}): {why}"
                ),
                500,
            ));
        }
        let remove: Vec<&str> = off
            .into_iter()
            .filter(|s| st.services.iter().any(|c| c.service == *s))
            .collect();
        if remove.is_empty() {
            return None;
        }
        self.phase(kind, "removing");
        let mut args = vec!["rm", "--stop", "--force"];
        args.extend(&remove);
        match self.compose(&args, REMOVE_TIMEOUT_MS, None, None).await {
            Ok(_) => None,
            Err(f) => {
                let (stderr, stdout) = f
                    .err
                    .as_ref()
                    .map(|e| (e.stderr.as_str(), e.stdout.as_str()))
                    .unwrap_or(("", ""));
                let why = [
                    last_non_empty(stderr),
                    last_non_empty(stdout),
                    f.detail.clone(),
                ]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or_default();
                Some(slice_utf16(
                    &format!("cannot remove {}: {why}", remove.join(", ")),
                    500,
                ))
            }
        }
    }

    /// Runs a pull or an `up` of a launch or rebuild as a start-scope command with its output split into lines per stream, decoded and
    /// passed to `on_output` (CTRL-STACK-020, CTRL-STACK-038, CTRL-STACK-039); `Err` is the failure's detail (CTRL-STACK-002).
    // @spec CTRL-STACK-020, CTRL-STACK-038, CTRL-STACK-039
    async fn streamed(
        &self,
        kind: StackActionKind,
        args: &[&str],
        plan: &StartPlan,
    ) -> Result<(), String> {
        // CTRL-STACK-065: the pull's limit is its own; an `up` keeps the launch's.
        let pull = args.contains(&"pull");
        let timeout_ms = if pull {
            PULL_TIMEOUT_MS
        } else {
            LAUNCH_TIMEOUT_MS
        };
        // One splitter per stream: a partial line of standard output is never joined to one of standard error.
        let state = Arc::new(Mutex::new(UpState::default()));
        let on_output = self.on_output.clone();
        let emit = {
            let state = state.clone();
            Arc::new(move |stream: OutputStream, l: SplitLine| {
                let event = match l {
                    SplitLine::Dropped(n) => Some(BuildEvent::Text {
                        stream,
                        line: format!("[output line of {n} characters dropped]"),
                    }),
                    SplitLine::Line(text) => decode_build_line(&text, stream),
                };
                let Some(event) = event else { return };
                {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    match &event {
                        BuildEvent::ComposeError { message } => {
                            st.last_error = Some(message.clone())
                        }
                        BuildEvent::Text { line, .. } => st.last_text = Some(line.clone()),
                        _ => {}
                    }
                }
                if let Some(f) = &on_output {
                    // A progress callback must not fail the action, nor hide the lines after the one it failed on.
                    let _ =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(kind, &event)));
                }
            })
        };
        let chunk_emit = emit.clone();
        let chunk_state = state.clone();
        let exec_output: OnOutput = Arc::new(move |chunk: &str, stream: OutputStream| {
            let lines = {
                let mut st = chunk_state.lock().unwrap_or_else(|e| e.into_inner());
                match stream {
                    OutputStream::Stdout => st.stdout.push(chunk),
                    OutputStream::Stderr => st.stderr.push(chunk),
                }
            };
            for l in lines {
                chunk_emit(stream, l);
            }
        });
        let ran = self
            .compose(args, timeout_ms, Some(plan), Some(exec_output))
            .await;
        for stream in [OutputStream::Stdout, OutputStream::Stderr] {
            let rest = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                match stream {
                    OutputStream::Stdout => st.stdout.end(),
                    OutputStream::Stderr => st.stderr.end(),
                }
            };
            for l in rest {
                emit(stream, l);
            }
        }
        if let Err(f) = ran {
            if pull && f.err.as_ref().is_some_and(|e| e.killed) {
                return Err(PULL_TIMEOUT_DETAIL.into());
            }
            // Compose ends a failed build with its error object; the line that says why is the last of its message.
            let (last_error, last_text) = {
                let st = state.lock().unwrap_or_else(|e| e.into_inner());
                (st.last_error.clone(), st.last_text.clone())
            };
            let error_line = last_error
                .as_deref()
                .map(last_non_empty)
                .unwrap_or_default();
            let message = f
                .err
                .as_ref()
                .map(|e| e.message.clone())
                .unwrap_or_default();
            let detail = [error_line, last_text.unwrap_or_default(), message, f.detail]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or_default();
            return Err(slice_utf16(&taken_port_detail(&detail), 500));
        }
        Ok(())
    }

    // @spec CTRL-RUNTIME-016, CTRL-RUNTIME-014, CTRL-RUNTIME-018, CTRL-STACK-002, CTRL-STACK-033, CTRL-STACK-034, CTRL-STACK-037, CTRL-STACK-065, CTRL-STACK-066
    async fn bring_up(&self, kind: StackActionKind) -> StackResult {
        let failed = |detail: String| StackResult {
            ok: false,
            detail: Some(detail),
            ..Default::default()
        };
        // CTRL-STACK-037: before the projections, in its own words.
        if let Some(r) = self.runtime.builder.dot_env_refusal() {
            return failed(r);
        }
        let before = match self.runtime.provision.before().await {
            Ok(b) => b,
            Err(d) => return failed(d),
        };
        // CTRL-STACK-033: each launch and rebuild detects the GPU again.
        self.runtime.builder.detect_gpu(&before.plan.stack).await;
        let plan = before.plan.clone();
        if let Some(removal) = self.remove_derived_off(kind, &plan).await {
            return failed(removal);
        }
        let checkout = self.runtime.builder.checkout();
        if !checkout {
            // CTRL-STACK-065, CTRL-STACK-066: the installed images come from the registry; the engines are built by `up`.
            self.phase(kind, "pulling");
            let policy = if kind == StackActionKind::Rebuild {
                "always"
            } else {
                "missing"
            };
            let pull = [
                "--progress",
                "json",
                "pull",
                "--ignore-buildable",
                "--policy",
                policy,
            ];
            if let Err(detail) = self.streamed(kind, &pull, &plan).await {
                return failed(detail);
            }
        }
        self.phase(kind, "compose-build");
        let warn = self.warn.clone();
        ensure_mounted_dirs(&self.data_dir, &move |m| warn(m)); // CTRL-RUNTIME-016
        // CTRL-STACK-002: a checkout builds on every launch; an install builds only on a rebuild (the engines).
        let mut up = vec!["--progress", "json", "up", "-d"];
        if checkout || kind == StackActionKind::Rebuild {
            up.push("--build");
        }
        up.push("--remove-orphans");
        if let Err(detail) = self.streamed(kind, &up, &plan).await {
            return failed(detail);
        }
        let delivered = before.after(None).await; // CTRL-RUNTIME-018
        if !delivered.ok {
            return failed(
                delivered
                    .detail
                    .unwrap_or_else(|| "a delivery failed".into()),
            );
        }
        self.phase(kind, "waiting");
        let started = self.clock.now_ms();
        loop {
            let st = self.status().await;
            if !st.docker.ok {
                return failed(format!(
                    "docker unavailable while waiting: {}",
                    st.docker.detail.unwrap_or_else(|| "unknown error".into())
                ));
            }
            let not_ready: Vec<&ContainerStatus> = st
                .services
                .iter()
                .filter(|c| is_long_running(c) && !is_ready(c))
                .collect();
            if not_ready.is_empty() {
                if !checkout {
                    self.remove_other_versions().await;
                }
                let services = st.services.clone();
                return self.with_one_shot_warnings(
                    StackResult {
                        ok: true,
                        services: Some(st.services),
                        ..Default::default()
                    },
                    &services,
                );
            }
            if self.clock.now_ms().saturating_sub(started) >= READY_TIMEOUT_MS {
                let detail = format!(
                    "not ready after {}s: {}",
                    READY_TIMEOUT_MS / 1000,
                    not_ready
                        .iter()
                        .map(|c| describe(c))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let services = st.services.clone();
                return self.with_one_shot_warnings(
                    StackResult {
                        ok: false,
                        detail: Some(detail),
                        services: Some(st.services),
                        ..Default::default()
                    },
                    &services,
                );
            }
            self.clock.sleep(POLL_INTERVAL_MS).await;
        }
    }

    /// What an update leaves behind, removed once an install's launch has every service ready: the local images labelled with another
    /// cohost version, without `--force` so that Docker keeps one a container still uses, and the runtime copies of other versions.
    /// An image with no version label is never named. Nothing here changes the launch's result: a failure is a warning, and a
    /// refused `image rm` is not even that.
    // @spec CTRL-STACK-070, CTRL-STACK-071
    async fn remove_other_versions(&self) {
        let version = self.runtime.builder.version().to_string();
        if let Err(detail) = self.remove_other_images(&version).await {
            (self.warn)(&format!(
                "the images of other cohost versions were not removed: {detail}"
            ));
        }
        let Some(runtime) = self.cwd.parent() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(runtime) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let other = name != *version && name != *"checkout";
            // A link is not followed: only a directory of the folder itself is a runtime copy.
            if other
                && entry.file_type().is_ok_and(|t| t.is_dir())
                && let Err(e) = std::fs::remove_dir_all(entry.path())
            {
                (self.warn)(&format!(
                    "the runtime copy {} was not removed: {e}",
                    entry.path().display()
                ));
            }
        }
    }

    async fn remove_other_images(&self, version: &str) -> Result<(), String> {
        let docker = self.runtime.builder.docker().await?;
        let run = async |args: Vec<String>| {
            let opts = ExecOptions {
                env: docker.env.clone(),
                cwd: self.cwd.clone(),
                timeout_ms: Some(REMOVE_TIMEOUT_MS),
                ..Default::default()
            };
            self.exec
                .exec(&docker.bin, &args, &opts)
                .await
                .map(|o| o.stdout)
                .map_err(|e| exec_detail(&e))
        };
        let filter = format!("label={VERSION_LABEL}");
        let listed = run(
            ["image", "ls", "--quiet", "--no-trunc", "--filter", &filter]
                .map(String::from)
                .to_vec(),
        )
        .await?;
        let mut ids: Vec<&str> = Vec::new();
        for id in listed.split('\n').map(str::trim) {
            if !id.is_empty() && !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Ok(());
        }
        let mut inspect: Vec<String> = ["image", "inspect", "--format", IMAGE_VERSION_FORMAT]
            .map(String::from)
            .to_vec();
        inspect.extend(ids.iter().map(|i| i.to_string()));
        let labels = run(inspect).await?;
        let mut rm: Vec<String> = ["image", "rm"].map(String::from).to_vec();
        for line in labels.split('\n') {
            // Only an id the listing gave is ever removed, and only with a label that names another version.
            if let Some((id, label)) = line.trim().split_once(' ')
                && ids.contains(&id)
                && !label.is_empty()
                && label != "<no value>"
                && label != version
                && !rm.iter().any(|x| x == id)
            {
                rm.push(id.to_string());
            }
        }
        if rm.len() > 2 {
            // Docker refuses an image a container uses and removes the rest: its failure is the expected case.
            let _ = run(rm).await;
        }
        Ok(())
    }

    /// The viewer-note one-shot through the per-unit runtime, which already runs the same docker binary and cwd.
    // @spec CTRL-STACK-009, CTRL-STACK-059
    pub async fn consolidate(&self) -> RuntimeResult {
        self.phase(StackActionKind::Consolidate, "running");
        self.runtime.consolidate().await
    }

    /// The memory re-embedding one-shot, run as `consolidate` is.
    // @spec CTRL-STACK-059
    pub async fn reembed(&self) -> RuntimeResult {
        self.phase(StackActionKind::Reembed, "running");
        self.runtime.reembed().await
    }

    /// The reflection pass one-shot, run as `consolidate` is. Applying the personality outbox it leaves is the caller's.
    // @spec CTRL-STACK-059
    pub async fn reflect(&self) -> RuntimeResult {
        self.phase(StackActionKind::Reflect, "running");
        self.runtime.reflect().await
    }

    // @spec CTRL-STACK-006
    pub async fn stop_all(&self) -> StackResult {
        self.phase(StackActionKind::Stop, "stopping");
        match self.compose(&["stop"], STOP_TIMEOUT_MS, None, None).await {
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

/// `<service> <count> <version json> <env json>` of one `docker inspect --format` line; the version is `None` when the label is absent,
/// empty or not a JSON string.
fn inspect_line(line: &str) -> Option<(&str, u64, Option<String>, &str)> {
    let (service, rest) = line.split_once(' ')?;
    let (count, rest) = rest.split_once(' ')?;
    let (version, env) = rest.split_once(' ')?;
    if service.is_empty()
        || env.is_empty()
        || count.is_empty()
        || !count.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let version = serde_json::from_str::<String>(version)
        .ok()
        .filter(|v| !v.is_empty());
    Some((service, count.parse().unwrap_or(u64::MAX), version, env))
}

/// The versions of a stack of another version than the app's `app` (CTRL-STACK-068): every distinct `version` the containers carry,
/// sorted by semantic-version precedence, when at least one differs from `app`; `None` when none carries one or all carry `app`.
// @spec CTRL-STACK-068
pub fn stack_versions(status: &StackStatus, app: &str) -> Option<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    for v in status.services.iter().filter_map(|c| c.version.as_ref()) {
        if !found.contains(v) {
            found.push(v.clone());
        }
    }
    if found.iter().all(|v| v == app) {
        return None;
    }
    found.sort_by(|a, b| semver_cmp(a, b));
    Some(found)
}

/// Semantic-version precedence (semver.org §11): the numeric core, then a pre-release below its release, pre-release identifiers
/// compared numerically when both are numbers and as text otherwise, build metadata ignored; text that is not a version sorts as
/// text after every version.
pub fn semver_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn parse(v: &str) -> Option<(Vec<u64>, Option<Vec<&str>>)> {
        let v = v.split_once('+').map_or(v, |(x, _)| x);
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p.split('.').collect::<Vec<_>>())),
            None => (v, None),
        };
        let nums: Option<Vec<u64>> = core.split('.').map(|n| n.parse().ok()).collect();
        let nums = nums.filter(|n| n.len() == 3)?;
        Some((nums, pre))
    }
    match (parse(a), parse(b)) {
        (Some((ca, pa)), Some((cb, pb))) => ca.cmp(&cb).then_with(|| match (pa, pb) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(x), Some(y)) => {
                for (i, j) in x.iter().zip(y.iter()) {
                    let o = match (i.parse::<u64>(), j.parse::<u64>()) {
                        (Ok(m), Ok(n)) => m.cmp(&n),
                        (Ok(_), Err(_)) => Ordering::Less,
                        (Err(_), Ok(_)) => Ordering::Greater,
                        _ => i.cmp(j),
                    };
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                x.len().cmp(&y.len())
            }
        }),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

/// An exit code: any JSON number that is a whole number, as JavaScript's `typeof === "number"` accepts `1` and `1.0` alike.
fn exit_code(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| {
        v.as_f64()
            .filter(|f| f.is_finite() && f.fract() == 0.0)
            .map(|f| f as i64)
    })
}

/// What one `up` accumulates while it runs: a line splitter per stream, and the last error and text line it printed.
#[derive(Default)]
struct UpState {
    stdout: LineSplitter,
    stderr: LineSplitter,
    last_error: Option<String>,
    last_text: Option<String>,
}

/// The last non-empty line of a text, trimmed.
fn last_non_empty(text: &str) -> String {
    text.split('\n')
        .map(js_trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

fn describe(c: &ContainerStatus) -> String {
    match c.health.as_deref().filter(|h| !h.is_empty()) {
        Some(h) => format!("{} ({}, {h})", c.service, c.status),
        None => format!("{} ({})", c.service, c.status),
    }
}
