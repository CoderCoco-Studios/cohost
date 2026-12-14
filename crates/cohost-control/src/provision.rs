//! Projections and credential delivery around every start (settings-store STORE-PROJ-003, STORE-DLV-001 to -006; control-plane
//! CTRL-RUNTIME-014, CTRL-RUNTIME-018). Before a `docker compose` command that may start a container, the control plane
//! refuses a `CONTROL_TOKEN` in its own process environment, writes every unit's projection and reads each container's
//! `State.StartedAt`; after it, it delivers each started unit's credentials message into the container's `/run/cohost` tmpfs through
//! `docker exec -i` with the message on standard input, and records the delivery (never a credential) in `control/deliveries.json` under the data folder.

use crate::compose::{StackRead, StartPlan, start_plan};
use crate::controller::RuntimeResult;
use crate::deliveries::{DeliveryRecord, control_token_refusal, read_deliveries, write_deliveries};
use crate::exec::{ExecError, ExecOutput};
use crate::manifest::{ServiceDef, service_manifest};
use crate::stack::is_container_id;
use crate::util::{js_trim, slice_utf16};
use cohost_config::units::UNIT_SETTINGS;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Default)]
pub struct DockerRunOpts {
    /// What the program reads on its standard input: a credentials message, so `Debug` never shows it.
    pub input: Option<String>,
    pub timeout_ms: Option<u64>,
}

impl std::fmt::Debug for DockerRunOpts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DockerRunOpts")
            .field("input", &self.input.as_ref().map(|_| "…"))
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

/// Runs the docker CLI with fixed arguments: `compose` commands run with the project's environment and working directory.
pub trait DockerRun {
    fn run(
        &self,
        args: &[String],
        opts: DockerRunOpts,
    ) -> impl Future<Output = Result<ExecOutput, ExecError>> + Send;
}

/// Where the control plane takes what it projects and delivers: the settings store, opened by the control plane alone.
pub trait CredentialSource {
    /// Writes every unit's projection (STORE-PROJ-003) and returns, from the same read, the settings and the secret paths that hold a
    /// credential (STORE-SET-008), from which the optional services are derived (CTRL-STACK-025); fails with the reason, naming no
    /// secret value.
    fn project(&self) -> impl Future<Output = Result<StackRead, String>> + Send;
    /// The credentials message of a unit id as text, or `None` for a unit that gets none (STORE-DLV-002).
    fn message(&self, unit: &str) -> impl Future<Output = Result<Option<String>, String>> + Send;
    /// The Pocket engine's token, empty when none is stored (STORE-DLV-006).
    fn pocket_token(&self) -> impl Future<Output = Result<String, String>> + Send;
}

/// One container of the project, as the delivery reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerStart {
    pub id: String,
    pub name: String,
    pub service: String,
    pub started_at: String,
    pub running: bool,
}

/// One line per container: id, name, Compose service, `State.StartedAt` and whether it runs.
const START_FORMAT: &str = "{{.Id}} {{.Name}} {{index .Config.Labels \"com.docker.compose.service\"}} {{.State.StartedAt}} {{.State.Running}}";
const STATUS_TIMEOUT_MS: u64 = 10_000;
const EXEC_TIMEOUT_MS: u64 = 30_000;

/// The command that writes a delivery into a container's `/run/cohost` tmpfs, through a temporary name and a rename.
pub const CREDENTIALS_SCRIPT: &str = "umask 077 && cat > /run/cohost/.credentials.json.tmp && mv /run/cohost/.credentials.json.tmp /run/cohost/credentials.json";
pub const POCKET_SCRIPT: &str = "umask 077 && cat > /run/cohost/.hf_token.tmp && mv /run/cohost/.hf_token.tmp /run/cohost/hf_token";

/// The container a `run -d --name` created, and the unit whose message it gets.
#[derive(Debug, Clone)]
pub struct OneShot {
    pub name: String,
    pub unit: String,
}

/// The preparation of a command that may start a container: the plan its Compose command is built from, and what to deliver after it.
pub struct Prepared {
    pub plan: StartPlan,
    after: Box<dyn FnOnce(Option<OneShot>) -> BoxFuture<'static, RuntimeResult> + Send>,
}

impl Prepared {
    pub fn new(
        plan: StartPlan,
        after: impl FnOnce(Option<OneShot>) -> BoxFuture<'static, RuntimeResult> + Send + 'static,
    ) -> Self {
        Self {
            plan,
            after: Box::new(after),
        }
    }

    /// Delivers to what the command started; `one_shot` is the container a `run -d --name` created.
    pub async fn after(self, one_shot: Option<OneShot>) -> RuntimeResult {
        (self.after)(one_shot).await
    }
}

/// What runs around every command that may start a container.
pub trait Provisioner {
    /// Refuses `CONTROL_TOKEN`, writes the projections, derives the optional services from the same store read and reads `StartedAt`; a
    /// refusal or failure names no secret value.
    fn before(&self) -> BoxFuture<'_, Result<Prepared, String>>;
}

pub struct ProvisionerOptions<D, S> {
    /// The data folder: `projections/` and `control/` are under it.
    pub data_dir: PathBuf,
    pub docker: D,
    pub env: BTreeMap<String, String>,
    pub source: S,
    pub manifest: Option<Vec<ServiceDef>>,
}

/// The first line of an error's text, cut to 300 UTF-16 units.
fn first_line(msg: &str) -> String {
    slice_utf16(msg.split('\n').next().unwrap_or(""), 300)
}

fn parse_start(line: &str) -> Option<ContainerStart> {
    let parts: Vec<&str> = js_trim(line).split(' ').collect();
    let [id, name, service, started_at, running] = parts[..] else {
        return None;
    };
    let name = name.strip_prefix('/').unwrap_or(name);
    if id.is_empty()
        || name.is_empty()
        || started_at.is_empty()
        || !matches!(running, "true" | "false")
    {
        return None;
    }
    Some(ContainerStart {
        id: id.into(),
        name: name.into(),
        service: service.into(),
        started_at: started_at.into(),
        running: running == "true",
    })
}

struct Inner<D, S> {
    data_dir: PathBuf,
    docker: D,
    env: BTreeMap<String, String>,
    source: S,
    manifest: Vec<ServiceDef>,
}

/// The delivery side of the control plane: `before`/`after` around a start, and the re-delivery to waiting units.
// @spec STORE-DLV-001, STORE-DLV-003, STORE-DLV-006, CTRL-RUNTIME-014, CTRL-RUNTIME-018
pub struct ComposeProvisioner<D, S>(Arc<Inner<D, S>>);

impl<D, S> Clone for ComposeProvisioner<D, S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Redelivered {
    pub delivered: Vec<String>,
    pub failures: Vec<String>,
}

impl<D: DockerRun + Send + Sync + 'static, S: CredentialSource + Send + Sync + 'static>
    ComposeProvisioner<D, S>
{
    pub fn new(o: ProvisionerOptions<D, S>) -> Self {
        Self(Arc::new(Inner {
            data_dir: o.data_dir,
            docker: o.docker,
            env: o.env,
            source: o.source,
            manifest: o.manifest.unwrap_or_else(|| service_manifest().to_vec()),
        }))
    }

    /// The containers of the project with their `StartedAt`; an error when Docker cannot say (`docker compose ps` or `docker inspect`
    /// failed), so no caller mistakes an unreadable project for an empty one.
    pub async fn containers(&self) -> Result<Vec<ContainerStart>, String> {
        let docker = &self.0.docker;
        let ps = ["compose", "ps", "--all", "-q"].map(String::from);
        let ids: Vec<String> = match docker
            .run(
                &ps,
                DockerRunOpts {
                    timeout_ms: Some(STATUS_TIMEOUT_MS),
                    ..Default::default()
                },
            )
            .await
        {
            Ok(o) => o
                .stdout
                .split('\n')
                .map(js_trim)
                .filter(|l| is_container_id(l))
                .map(String::from)
                .collect(),
            Err(e) => {
                return Err(format!(
                    "cannot list the project's containers (docker compose ps failed: {})",
                    first_line(&e.message)
                ));
            }
        };
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args: Vec<String> = ["inspect", "--format", START_FORMAT]
            .map(String::from)
            .to_vec();
        args.extend(ids);
        match docker
            .run(
                &args,
                DockerRunOpts {
                    timeout_ms: Some(STATUS_TIMEOUT_MS),
                    ..Default::default()
                },
            )
            .await
        {
            Ok(o) => Ok(o.stdout.split('\n').filter_map(parse_start).collect()),
            Err(e) => Err(format!(
                "cannot read the containers' start times (docker inspect failed: {})",
                first_line(&e.message)
            )),
        }
    }

    /// The unit whose message a container of Compose service `service` gets: its manifest unit, `memory` for the one-shots.
    fn unit_of(&self, service: &str) -> Option<String> {
        if matches!(service, "consolidate" | "reembed" | "reflect") {
            return Some("memory".into());
        }
        self.0
            .manifest
            .iter()
            .find(|d| d.compose_name == service)
            .map(|d| d.id.to_string())
    }

    /// Writes `text` into the container's `/run/cohost` through `docker exec -i`; the failure names the unit and the status.
    async fn push(
        &self,
        container: &str,
        unit: &str,
        script: &str,
        text: String,
    ) -> Option<String> {
        let args: Vec<String> = ["exec", "-i", container, "sh", "-c", script]
            .map(String::from)
            .to_vec();
        match self
            .0
            .docker
            .run(
                &args,
                DockerRunOpts {
                    input: Some(text),
                    timeout_ms: Some(EXEC_TIMEOUT_MS),
                },
            )
            .await
        {
            Ok(_) => None,
            Err(e) => {
                let status = e
                    .code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| first_line(&e.message));
                Some(format!(
                    "the credentials of {unit} could not be delivered (docker exec exited {status})"
                ))
            }
        }
    }

    /// Delivers to one container of Compose service `c.service`; `None` when there is nothing to deliver, else the unit and the
    /// failure if it did not go through.
    async fn deliver_to(
        &self,
        c: &ContainerStart,
        records: &mut BTreeMap<String, DeliveryRecord>,
    ) -> Option<(String, Option<String>)> {
        if c.service == "tts-pocket" {
            let token = match self.0.source.pocket_token().await {
                Ok(t) => t,
                Err(e) => {
                    return Some((
                        "tts-pocket".into(),
                        Some(format!(
                            "the Pocket token could not be read: {}",
                            first_line(&e)
                        )),
                    ));
                }
            };
            let error = self.push(&c.id, "tts-pocket", POCKET_SCRIPT, token).await;
            if error.is_none() {
                records.insert(
                    c.service.clone(),
                    DeliveryRecord {
                        unit: "tts-pocket".into(),
                        container: c.id.clone(),
                        started_at: c.started_at.clone(),
                    },
                );
            }
            return Some(("tts-pocket".into(), error));
        }
        let unit = self.unit_of(&c.service)?;
        let text = match self.0.source.message(&unit).await {
            Ok(Some(t)) => t,
            Ok(None) => return None,
            Err(e) => {
                return Some((
                    unit.clone(),
                    Some(format!(
                        "the credentials of {unit} could not be read: {}",
                        first_line(&e)
                    )),
                ));
            }
        };
        let error = self.push(&c.id, &unit, CREDENTIALS_SCRIPT, text).await;
        if error.is_none() {
            records.insert(
                c.service.clone(),
                DeliveryRecord {
                    unit: unit.clone(),
                    container: c.id.clone(),
                    started_at: c.started_at.clone(),
                },
            );
        }
        Some((unit, error))
    }

    // @spec STORE-TOK-005, STORE-PROJ-003, STORE-DLV-003, CTRL-RUNTIME-014, CTRL-RUNTIME-018, CTRL-STACK-025
    pub async fn prepare(&self) -> Result<Prepared, String> {
        if let Some(r) = control_token_refusal(&self.0.env) {
            return Err(r);
        }
        let read = self
            .0
            .source
            .project()
            .await
            .map_err(|e| format!("the projections could not be written: {}", first_line(&e)))?;
        let plan = start_plan(&read);
        // Without the containers' start times nothing can tell which containers a command starts: stop before it runs.
        let seen: HashMap<String, String> = self
            .containers()
            .await
            .map_err(|e| format!("{e}; nothing was started, so no credentials would be delivered to the wrong container"))?
            .into_iter()
            .map(|c| (c.id, c.started_at))
            .collect();
        let this = self.clone();
        Ok(Prepared::new(plan, move |one_shot| {
            Box::pin(async move { this.deliver_after(seen, one_shot).await })
        }))
    }

    async fn deliver_after(
        &self,
        seen: HashMap<String, String>,
        one_shot: Option<OneShot>,
    ) -> RuntimeResult {
        let mut records = read_deliveries(&self.0.data_dir);
        let mut failures: Vec<String> = Vec::new();
        if let Some(o) = &one_shot {
            match self.0.source.message(&o.unit).await {
                Ok(Some(text)) => {
                    failures.extend(self.push(&o.name, &o.unit, CREDENTIALS_SCRIPT, text).await)
                }
                Ok(None) => {}
                Err(e) => failures.push(format!(
                    "the credentials of {} could not be read: {}",
                    o.unit,
                    first_line(&e)
                )),
            }
        }
        match self.containers().await {
            Err(e) => failures.push(format!(
                "{e}; the started units were not delivered to: the app delivers to them while it runs, and a Restart of a unit that still waits delivers to it"
            )),
            Ok(now) => {
                for c in &now {
                    if !c.running || one_shot.as_ref().is_some_and(|o| o.name == c.name) {
                        continue;
                    }
                    // Started by this command, or started since its recorded delivery (Docker restarted it, and it waits for its credentials).
                    let started = seen.get(&c.id) != Some(&c.started_at);
                    let stale = records
                        .get(&c.service)
                        .is_some_and(|r| r.started_at != c.started_at || r.container != c.id);
                    if !started && !stale {
                        continue;
                    }
                    if let Some((_, Some(error))) = self.deliver_to(c, &mut records).await {
                        failures.push(error);
                    }
                }
            }
        }
        if let Err(e) = write_deliveries(&self.0.data_dir, &records) {
            failures.push(format!(
                "cannot record the deliveries: {}",
                first_line(&e.to_string())
            ));
        }
        if failures.is_empty() {
            RuntimeResult::ok()
        } else {
            RuntimeResult::fail(failures.join("; "))
        }
    }

    /// Delivers to every running unit that gets a message and either is in `waiting` (its heartbeat says `waiting for credentials`) or
    /// whose `StartedAt` differs from its recorded delivery, skipping a unit in `ready` with no recorded delivery (it already holds its
    /// credentials); `tts-pocket` by `StartedAt` alone (STORE-DLV-005).
    // @spec STORE-DLV-005, STORE-DLV-006
    pub async fn redeliver(
        &self,
        waiting: &BTreeSet<String>,
        ready: &BTreeSet<String>,
    ) -> Redelivered {
        let mut records = read_deliveries(&self.0.data_dir);
        let mut out = Redelivered::default();
        let all = match self.containers().await {
            Ok(a) => a,
            Err(e) => {
                return Redelivered {
                    delivered: vec![],
                    failures: vec![e],
                };
            }
        };
        for c in &all {
            if !c.running || matches!(c.service.as_str(), "consolidate" | "reembed" | "reflect") {
                continue;
            }
            let unit = if c.service == "tts-pocket" {
                Some("tts-pocket".to_string())
            } else {
                self.unit_of(&c.service)
            };
            let Some(unit) = unit else { continue };
            if unit != "tts-pocket" {
                let def = UNIT_SETTINGS.iter().find(|u| u.id == unit);
                if def.is_none_or(|d| d.secrets.is_empty() && !d.state_key) {
                    continue;
                }
            }
            let record = records.get(&c.service);
            let restarted = match record {
                None => !ready.contains(&unit),
                Some(r) => r.started_at != c.started_at || r.container != c.id,
            };
            if !waiting.contains(&unit) && !restarted {
                continue;
            }
            if unit != "tts-pocket"
                && record.is_none()
                && ready.contains(&unit)
                && !waiting.contains(&unit)
            {
                continue;
            }
            match self.deliver_to(c, &mut records).await {
                Some((_, Some(error))) => out.failures.push(error),
                Some((unit, None)) => out.delivered.push(unit),
                None => {}
            }
        }
        if let Err(e) = write_deliveries(&self.0.data_dir, &records) {
            out.failures.push(format!(
                "cannot record the deliveries: {}",
                first_line(&e.to_string())
            ));
        }
        out
    }
}

impl<D: DockerRun + Send + Sync + 'static, S: CredentialSource + Send + Sync + 'static> Provisioner
    for ComposeProvisioner<D, S>
{
    fn before(&self) -> BoxFuture<'_, Result<Prepared, String>> {
        Box::pin(self.prepare())
    }
}

/// No projection and no delivery: for a test of the commands alone. Its plan derives every optional service off (`plan` can replace
/// it) and uses the `stack` defaults with the GPU overlay off, so no GPU detection runs.
pub struct NoProvision(pub StartPlan);

impl NoProvision {
    pub fn new() -> Self {
        use crate::compose::{
            Gpu, OPTIONAL_SERVICES, STACK_DEFAULTS, ServiceDerivation, StackSettings,
        };
        Self(StartPlan {
            stack: StackSettings {
                gpu: Gpu::Off,
                ..STACK_DEFAULTS
            },
            derivation: OPTIONAL_SERVICES
                .iter()
                .map(|s| ServiceDerivation {
                    service: s.service,
                    on: false,
                    reason: Some("not provisioned (test)".into()),
                })
                .collect(),
        })
    }
}

impl Default for NoProvision {
    fn default() -> Self {
        Self::new()
    }
}

impl Provisioner for NoProvision {
    fn before(&self) -> BoxFuture<'_, Result<Prepared, String>> {
        let plan = self.0.clone();
        Box::pin(async move {
            Ok(Prepared::new(plan, |_| {
                Box::pin(async { RuntimeResult::ok() })
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_debug_of_the_docker_options_does_not_show_the_input() {
        let opts = DockerRunOpts {
            input: Some("test-value-1".into()),
            timeout_ms: Some(30_000),
        };
        let text = format!("{opts:?}");
        assert!(!text.contains("test-value-1"), "{text}");
        assert!(text.contains("30000"), "{text}");
    }
}
