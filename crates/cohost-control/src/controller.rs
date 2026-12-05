//! The controller: the safety guards (manifest-only ids, infrastructure) and the resume/fresh orchestration (stop, reset groups, start)
//! on top of a runtime. UI-agnostic: the dashboard and `cohostctl` share it. The runtime, the consumer-group reset and the audit sink
//! are traits so a test needs no Docker and no Redis.

use crate::manifest::{ServiceDef, StartMode, find_in, service_manifest};
use std::future::Future;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleAction {
    Start,
    Stop,
    Restart,
}

impl LifecycleAction {
    pub fn as_str(self) -> &'static str {
        match self {
            LifecycleAction::Start => "start",
            LifecycleAction::Stop => "stop",
            LifecycleAction::Restart => "restart",
        }
    }
}

/// Why a request was refused before anything ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Unknown,
    Forbidden,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::Unknown => "unknown",
            Refusal::Forbidden => "forbidden",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeResult {
    pub ok: bool,
    pub detail: Option<String>,
}

impl RuntimeResult {
    pub fn ok() -> Self {
        Self {
            ok: true,
            detail: None,
        }
    }
    pub fn fail(detail: impl Into<String>) -> Self {
        Self {
            ok: false,
            detail: non_empty(Some(detail.into())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlResult {
    pub ok: bool,
    pub detail: Option<String>,
    /// Set when the request was refused (404 / 403) and nothing was executed.
    pub refused: Option<Refusal>,
}

impl ControlResult {
    fn refused(r: Refusal, detail: String) -> Self {
        Self {
            ok: false,
            detail: Some(detail),
            refused: Some(r),
        }
    }
    fn from_runtime(r: RuntimeResult) -> Self {
        Self {
            ok: r.ok,
            detail: non_empty(r.detail),
            refused: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StartOptions {
    /// The isolation preset, in order; the runtime serialises it into `COHOST_ISOLATION` (CTRL-RUNTIME-009).
    pub env: Option<Vec<(String, String)>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ActionOptions {
    pub mode: Option<StartMode>,
    /// Start with the unit's isolation preset.
    pub isolated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleRecord {
    pub service: String,
    pub action: LifecycleAction,
    pub by: String,
    pub ok: bool,
    pub detail: Option<String>,
}

pub trait Runtime {
    fn start(&self, id: &str, opts: &StartOptions) -> impl Future<Output = RuntimeResult> + Send;
    fn stop(&self, id: &str) -> impl Future<Output = RuntimeResult> + Send;
    fn restart(&self, id: &str, opts: &StartOptions) -> impl Future<Output = RuntimeResult> + Send;
}

/// Resets one consumer group to `$`, creating it if missing.
pub trait GroupResetter {
    fn reset_group(&self, group: &str) -> impl Future<Output = Result<(), String>> + Send;
}

/// Publishes the `service.lifecycle` record. A failure is swallowed by the controller.
pub trait Audit {
    fn record(&self, rec: &LifecycleRecord) -> impl Future<Output = Result<(), String>> + Send;
}

pub struct ControllerOptions<R, G, A> {
    pub runtime: R,
    pub groups: G,
    pub audit: Option<A>,
    /// `dashboard` or `cohostctl`, recorded in the audit event.
    pub by: String,
    /// The program's `--advanced` flag: allow infrastructure mutations.
    pub advanced: bool,
    /// A manifest other than the service manifest (tests only).
    pub manifest: Option<Vec<ServiceDef>>,
}

/// Resets every group in order and stops at the first failure.
// @spec CTRL-GUARD-004
pub async fn reset_consumer_groups<G: GroupResetter>(r: &G, groups: &[&str]) -> RuntimeResult {
    for g in groups {
        if let Err(e) = r.reset_group(g).await {
            return RuntimeResult::fail(format!("consumer group reset failed: {e}"));
        }
    }
    RuntimeResult::ok()
}

pub struct ServiceController<R, G, A> {
    o: ControllerOptions<R, G, A>,
    manifest: Vec<ServiceDef>,
}

impl<R: Runtime, G: GroupResetter, A: Audit> ServiceController<R, G, A> {
    pub fn new(mut o: ControllerOptions<R, G, A>) -> Self {
        let manifest = o
            .manifest
            .take()
            .unwrap_or_else(|| service_manifest().to_vec());
        Self { o, manifest }
    }

    pub async fn start(&self, id: &str, opts: ActionOptions) -> ControlResult {
        self.act(LifecycleAction::Start, id, opts).await
    }

    pub async fn stop(&self, id: &str) -> ControlResult {
        self.act(LifecycleAction::Stop, id, ActionOptions::default())
            .await
    }

    pub async fn restart(&self, id: &str, opts: ActionOptions) -> ControlResult {
        self.act(LifecycleAction::Restart, id, opts).await
    }

    // @spec CTRL-GUARD-001, CTRL-GUARD-003
    fn guard(&self, id: &str) -> Result<&ServiceDef, ControlResult> {
        let Some(def) = find_in(&self.manifest, id) else {
            return Err(ControlResult::refused(
                Refusal::Unknown,
                "unknown service".into(),
            ));
        };
        if def.infra && !self.o.advanced {
            return Err(ControlResult::refused(
                Refusal::Forbidden,
                format!(
                    "{id} is infrastructure; start the dashboard with mise run dashboard --advanced, or pass --advanced to cohostctl start, stop or restart, to control it"
                ),
            ));
        }
        Ok(def)
    }

    // @spec CTRL-GUARD-004, CTRL-GUARD-005, CTRL-GUARD-006, CTRL-GUARD-007, CTRL-GUARD-008
    async fn act(&self, action: LifecycleAction, id: &str, a: ActionOptions) -> ControlResult {
        let def = match self.guard(id) {
            Ok(d) => d,
            Err(refusal) => return refusal,
        };
        let mode = if def.infra {
            StartMode::Resume
        } else {
            a.mode.unwrap_or(def.default_mode)
        };
        let start = StartOptions {
            env: (a.isolated && !def.infra).then(|| preset(def)),
        };
        let fresh = mode == StartMode::Fresh && !def.groups.is_empty();
        let res = match action {
            LifecycleAction::Stop => self.o.runtime.stop(def.id).await,
            LifecycleAction::Start => {
                if a.isolated && !def.infra {
                    let closure = self.start_required(def).await;
                    // The named unit is not executed when a required unit failed, so it gets no audit record of its own.
                    if !closure.ok {
                        return ControlResult {
                            ok: false,
                            detail: closure.detail,
                            refused: None,
                        };
                    }
                }
                self.start_unit(def, &start, fresh).await
            }
            LifecycleAction::Restart if !fresh && start.env.is_none() => {
                self.o.runtime.restart(def.id, &start).await
            }
            LifecycleAction::Restart => {
                // stop -> reset (only after the stop resolved) -> start
                let stopped = self.o.runtime.stop(def.id).await;
                if stopped.ok {
                    self.start_unit(def, &start, fresh).await
                } else {
                    stopped
                }
            }
        };
        self.audit(def.id, action, &res).await;
        ControlResult::from_runtime(res)
    }

    async fn start_unit(
        &self,
        def: &ServiceDef,
        opts: &StartOptions,
        fresh: bool,
    ) -> RuntimeResult {
        if fresh {
            let reset = reset_consumer_groups(&self.o.groups, def.groups).await;
            if !reset.ok {
                return reset;
            }
        }
        self.o.runtime.start(def.id, opts).await
    }

    /// Starts the units `def` requires, transitively and depth-first in `requires` order (each once), each isolated and in its own
    /// default mode, each audited as its own start. Stops at the first failure.
    async fn start_required(&self, def: &ServiceDef) -> RuntimeResult {
        for step in closure(&self.manifest, def) {
            let r = match step {
                Step::Missing(rid) => {
                    return RuntimeResult::fail(format!(
                        "required unit {rid} is not in the manifest"
                    ));
                }
                Step::Unit(r) => r,
            };
            let opts = StartOptions {
                env: (!r.infra).then(|| preset(r)),
            };
            let fresh = r.default_mode == StartMode::Fresh && !r.groups.is_empty() && !r.infra;
            let res = self.start_unit(r, &opts, fresh).await;
            self.audit(r.id, LifecycleAction::Start, &res).await;
            if !res.ok {
                let why = non_empty(res.detail)
                    .map(|d| format!(": {d}"))
                    .unwrap_or_default();
                return RuntimeResult::fail(format!("required unit {} failed to start{why}", r.id));
            }
        }
        RuntimeResult::ok()
    }

    /// The audit is best effort (the bus can be down while redis stops): a failure is swallowed.
    async fn audit(&self, service: &str, action: LifecycleAction, res: &RuntimeResult) {
        if let Some(audit) = &self.o.audit {
            let rec = LifecycleRecord {
                service: service.to_string(),
                action,
                by: self.o.by.clone(),
                ok: res.ok,
                detail: non_empty(res.detail.clone()),
            };
            let _ = audit.record(&rec).await;
        }
    }
}

fn preset(def: &ServiceDef) -> Vec<(String, String)> {
    def.isolated_env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

enum Step<'a> {
    Unit(&'a ServiceDef),
    Missing(&'a str),
}

/// The units `def` requires in start order: transitive, depth-first in `requires` order, each once (a cycle ends at the unit already
/// seen), `def` itself never included. An id the manifest lacks is a `Missing` step, where the walk would have reached it.
fn closure<'a>(manifest: &'a [ServiceDef], def: &'a ServiceDef) -> Vec<Step<'a>> {
    fn walk<'a>(
        manifest: &'a [ServiceDef],
        d: &'a ServiceDef,
        seen: &mut Vec<&'a str>,
        out: &mut Vec<Step<'a>>,
    ) -> bool {
        for rid in d.requires {
            if seen.contains(rid) {
                continue;
            }
            seen.push(rid);
            let Some(r) = find_in(manifest, rid) else {
                out.push(Step::Missing(rid));
                return false;
            };
            if !walk(manifest, r, seen, out) {
                return false;
            }
            out.push(Step::Unit(r));
        }
        true
    }
    let mut out = Vec::new();
    walk(manifest, def, &mut vec![def.id], &mut out);
    out
}

/// A detail the callers print or record only when it says something: an empty one is none.
fn non_empty(detail: Option<String>) -> Option<String> {
    detail.filter(|d| !d.is_empty())
}
