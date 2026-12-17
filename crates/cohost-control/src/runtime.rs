//! `docker compose up -d|stop|restart <composeName>` through the docker CLI, each built by the Compose argv builder: `up` and a recreate
//! as start-scope commands, `stop` and a native `restart` as observe-scope commands (CTRL-STACK-032), and the one-shot jobs
//! `consolidate`, `reembed` and `reflect` (CTRL-RUNTIME-010, CTRL-RUNTIME-011, CTRL-RUNTIME-023).

use crate::compose::{
    ComposeBuilder, ComposeBuilderOptions, ComposeCommand, StackReader, StartOpts,
};
use crate::controller::{Runtime, RuntimeResult, StartOptions};
use crate::exec::{Exec, ExecOptions};
use crate::logs_dir::{ensure_memory_dir, ensure_mounted_dirs, stderr_warn};
use crate::manifest::{ServiceDef, find_in, service_manifest};
use crate::process::AbortOnDrop;
use crate::provision::{OneShot, Provisioner};
use crate::stack::exec_detail;
use crate::util::{js_trim, slice_utf16};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

/// A consolidation pass makes model calls and can take minutes; the lifecycle verbs' 120 s would kill it.
pub const CONSOLIDATE_TIMEOUT_MS: u64 = 30 * 60_000;

type Warn = Arc<dyn Fn(&str) + Send + Sync>;

pub struct ComposeRuntimeOptions<E, S> {
    pub compose: ComposeBuilderOptions<E, S>,
    /// A manifest other than the service manifest (tests only).
    pub manifest: Option<Vec<ServiceDef>>,
    /// What runs around a command that may start a container: the projections and the delivery.
    pub provision: Arc<dyn Provisioner + Send + Sync>,
    /// Where a warning goes (the data folder's `logs` directory could not be created); standard error by default.
    pub warn: Option<Warn>,
}

// @spec CTRL-RUNTIME-001
pub struct ComposeRuntime<E, S> {
    exec: E,
    root: PathBuf,
    data_dir: PathBuf,
    env: BTreeMap<String, String>,
    manifest: Vec<ServiceDef>,
    pub(crate) provision: Arc<dyn Provisioner + Send + Sync>,
    warn: Warn,
    /// The Compose argv builder every command of this runtime goes through.
    pub builder: ComposeBuilder<E, S>,
}

fn last_line(text: &str) -> String {
    text.split('\n')
        .map(js_trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

/// The name of a one-shot's container: the job and a random suffix, so two runs never collide.
fn one_shot_name(job: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(millis ^ COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    format!(
        "cohost-{job}-{}{}",
        base36(millis),
        base36(h.finish() % 1_000_000)
    )
}

fn base36(mut n: u64) -> String {
    if n == 0 {
        return "0".into();
    }
    let mut digits = Vec::new();
    while n > 0 {
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
    }
    digits.reverse();
    String::from_utf8(digits).expect("base-36 digits are ASCII")
}

/// JavaScript's `Number(text)` for the text of an exit status: empty is 0, anything that is not a decimal number is `NaN` (`None`).
fn js_number(text: &str) -> Option<f64> {
    let t = js_trim(text);
    if t.is_empty() {
        return Some(0.0);
    }
    if !t.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c)) {
        return None;
    }
    t.parse::<f64>().ok()
}

impl<E: Exec + Clone + Send + Sync + 'static, S: StackReader + Send + Sync> ComposeRuntime<E, S> {
    pub fn new(o: ComposeRuntimeOptions<E, S>) -> Self {
        let (exec, root, env) = (
            o.compose.exec.clone(),
            o.compose.runtime_dir(),
            o.compose.env.clone(),
        );
        Self {
            exec,
            root,
            data_dir: o.compose.data_dir.clone(),
            env,
            manifest: o.manifest.unwrap_or_else(|| service_manifest().to_vec()),
            provision: o.provision,
            warn: o.warn.unwrap_or_else(|| Arc::new(stderr_warn)),
            builder: ComposeBuilder::new(o.compose),
        }
    }

    fn ensure_logs(&self) {
        let warn = self.warn.clone();
        ensure_mounted_dirs(&self.data_dir, &move |m| warn(m));
    }

    /// Runs a built command, or returns why it could not be built.
    async fn run_built(&self, cmd: Result<ComposeCommand, String>) -> RuntimeResult {
        let cmd = match cmd {
            Ok(c) => c,
            Err(d) => return RuntimeResult::fail(d),
        };
        let opts = ExecOptions {
            env: cmd.env,
            cwd: self.root.clone(),
            ..Default::default()
        };
        match self.exec.exec(&cmd.bin, &cmd.args, &opts).await {
            Ok(_) => RuntimeResult::ok(),
            Err(e) => RuntimeResult::fail(exec_detail(&e)),
        }
    }

    // @spec CTRL-RUNTIME-014, CTRL-RUNTIME-016, CTRL-RUNTIME-003, CTRL-RUNTIME-004, CTRL-RUNTIME-009, CTRL-RUNTIME-013, CTRL-STACK-012, CTRL-STACK-032, CTRL-STACK-037
    async fn run(
        &self,
        id: &str,
        verb: &[&str],
        preset: Option<&[(String, String)]>,
    ) -> RuntimeResult {
        let Some(def) = find_in(&self.manifest, id) else {
            return RuntimeResult::fail(format!(
                "unknown service: {}",
                serde_json::to_string(id).unwrap_or_default()
            ));
        };
        // CTRL-STACK-037: a leftover .env stops the action before anything, with the refusal's own words.
        if let Some(r) = self.builder.dot_env_refusal() {
            return RuntimeResult::fail(r);
        }
        // `stop` only stops: observe scope, no projection and no delivery (CTRL-RUNTIME-014).
        let mut args: Vec<&str> = verb.to_vec();
        args.push(def.compose_name);
        if verb[0] == "stop" {
            return self.run_built(self.builder.observe(&args).await).await;
        }
        let before = match self.provision.before().await {
            Ok(b) => b,
            Err(d) => return RuntimeResult::fail(d),
        };
        self.ensure_logs(); // CTRL-RUNTIME-016
        // A native `restart` is an observe-scope command (CTRL-STACK-032); `up` and a recreate are start-scope commands.
        let cmd = if verb[0] == "restart" {
            self.builder.observe(&args).await
        } else {
            self.builder
                .start(
                    &before.plan,
                    &args,
                    StartOpts {
                        named: Some(def.compose_name),
                        isolation: preset,
                    },
                )
                .await
        };
        let r = self.run_built(cmd).await;
        if !r.ok {
            return r;
        }
        before.after(None).await // CTRL-RUNTIME-018
    }

    /// Runs the one-shot viewer-note consolidation (`docker compose run -d --rm --name <name> consolidate`), delivers the memory unit's
    /// credentials to it, follows its output and waits for it to exit. A job, not a service: the argv is fixed apart from the generated
    /// name and takes nothing from the caller. `run` starts postgres and ollama if they are down.
    // @spec CTRL-RUNTIME-010, CTRL-STACK-012
    pub async fn consolidate(&self) -> RuntimeResult {
        self.one_shot("consolidate").await
    }

    /// Runs the one-shot memory re-embedding, a fixed job like `consolidate`.
    // @spec CTRL-RUNTIME-011
    pub async fn reembed(&self) -> RuntimeResult {
        self.one_shot("reembed").await
    }

    /// Runs the one-shot memory reflection pass, a fixed job like `consolidate`. The pass leaves the personality outbox in the data folder's `memory`,
    /// which is created here first so it belongs to the user running the control plane and not to Compose's root.
    // @spec CTRL-RUNTIME-023, CTRL-STACK-061
    pub async fn reflect(&self) -> RuntimeResult {
        self.one_shot("reflect").await
    }

    // @spec CTRL-RUNTIME-010, CTRL-RUNTIME-011, CTRL-RUNTIME-023, CTRL-RUNTIME-018, CTRL-STACK-032
    async fn one_shot(&self, job: &str) -> RuntimeResult {
        if let Some(r) = self.builder.dot_env_refusal() {
            return RuntimeResult::fail(r); // CTRL-STACK-037
        }
        let before = match self.provision.before().await {
            Ok(b) => b,
            Err(d) => return RuntimeResult::fail(d),
        };
        self.ensure_logs(); // CTRL-RUNTIME-016
        if job == "reflect"
            && let Err(d) = ensure_memory_dir(&self.data_dir)
        {
            return RuntimeResult::fail(d); // CTRL-STACK-061
        }
        let name = one_shot_name(job);
        let cmd = match self
            .builder
            .start(
                &before.plan,
                &["run", "-d", "--rm", "--name", &name, job],
                StartOpts {
                    named: Some(job),
                    ..Default::default()
                },
            )
            .await
        {
            Ok(c) => c,
            Err(d) => return RuntimeResult::fail(d),
        };
        let bin = cmd.bin.clone();
        let run_opts = ExecOptions {
            env: cmd.env,
            cwd: self.root.clone(),
            ..Default::default()
        };
        if let Err(e) = self.exec.exec(&bin, &cmd.args, &run_opts).await {
            return RuntimeResult::fail(exec_detail(&e));
        }
        // Waiting and following start before the delivery, so a pass that ends at once is still seen before Docker removes it.
        let long = ExecOptions {
            env: self.env.clone(),
            cwd: self.root.clone(),
            timeout_ms: Some(CONSOLIDATE_TIMEOUT_MS),
            ..Default::default()
        };
        let spawn = |args: Vec<String>| {
            let (exec, bin, opts) = (self.exec.clone(), bin.clone(), long.clone());
            tokio::spawn(async move { exec.exec(&bin, &args, &opts).await })
        };
        let waited = spawn(vec!["wait".into(), name.clone()]);
        let followed = spawn(vec!["logs".into(), "-f".into(), name.clone()]);
        // Dropping this action ends both, so no `docker wait` or `docker logs -f` outlives a cancelled one-shot.
        let _guard = AbortOnDrop(vec![waited.abort_handle(), followed.abort_handle()]);
        // Let both start before the delivery does any work, as the two processes were started before it in the TypeScript.
        tokio::task::yield_now().await;
        let delivered = before
            .after(Some(OneShot {
                name: name.clone(),
                unit: "memory".into(),
            }))
            .await;
        let plain = ExecOptions {
            env: self.env.clone(),
            cwd: self.root.clone(),
            ..Default::default()
        };
        let remove = || async {
            // Already gone is fine.
            let _ = self
                .exec
                .exec(
                    &bin,
                    &["rm".to_string(), "-f".to_string(), name.clone()],
                    &plain,
                )
                .await;
        };
        if !delivered.ok {
            remove().await;
            let _ = tokio::join!(waited, followed);
            return delivered;
        }
        let (w, logs) = tokio::join!(waited, followed);
        let w = w.unwrap_or_else(|e| {
            Err(crate::exec::ExecError::new(format!(
                "the wait did not finish: {e}"
            )))
        });
        let (out, err_text) = match logs {
            Ok(Ok(o)) => (o.stdout, o.stderr),
            Ok(Err(e)) => (e.stdout, e.stderr),
            Err(_) => (String::new(), String::new()),
        };
        let tail = {
            let e = js_trim(&err_text);
            let from = if e.is_empty() {
                last_line(&out)
            } else {
                e.to_string()
            };
            slice_utf16(&from, 500)
        };
        let w = match w {
            Ok(w) => w,
            Err(e) => {
                // A job that does not end within the wait is removed, so it holds no credentials and no lock beyond the action.
                remove().await;
                return RuntimeResult::fail(format!(
                    "{job} did not finish ({}); its container {name} was removed",
                    exec_detail(&e)
                ));
            }
        };
        match js_number(&w.stdout) {
            Some(0.0) => {
                let last = last_line(&out);
                if last.is_empty() {
                    RuntimeResult::ok()
                } else {
                    RuntimeResult {
                        ok: true,
                        detail: Some(slice_utf16(&last, 500)),
                    }
                }
            }
            status => {
                if tail.is_empty() {
                    RuntimeResult::fail(format!(
                        "exit {}",
                        status.map_or_else(
                            || js_trim(&w.stdout).to_string(),
                            |n| if n.fract() == 0.0 {
                                format!("{}", n as i64)
                            } else {
                                n.to_string()
                            }
                        )
                    ))
                } else {
                    RuntimeResult::fail(tail)
                }
            }
        }
    }

    pub async fn start(&self, id: &str, opts: &StartOptions) -> RuntimeResult {
        self.run(id, &["up", "-d"], opts.env.as_deref()).await
    }

    pub async fn stop(&self, id: &str) -> RuntimeResult {
        self.run(id, &["stop"], None).await
    }

    // @spec CTRL-RUNTIME-002
    pub async fn restart(&self, id: &str, opts: &StartOptions) -> RuntimeResult {
        // `restart` keeps the container's env; recreate through `up` when overrides must be applied.
        match opts.env.as_deref() {
            Some(env) if !env.is_empty() => {
                self.run(id, &["up", "-d", "--force-recreate"], Some(env))
                    .await
            }
            _ => self.run(id, &["restart"], None).await,
        }
    }
}

impl<E: Exec + Clone + Send + Sync + 'static, S: StackReader + Send + Sync> Runtime
    for ComposeRuntime<E, S>
{
    fn start(&self, id: &str, opts: &StartOptions) -> impl Future<Output = RuntimeResult> + Send {
        ComposeRuntime::start(self, id, opts)
    }
    fn stop(&self, id: &str) -> impl Future<Output = RuntimeResult> + Send {
        ComposeRuntime::stop(self, id)
    }
    fn restart(&self, id: &str, opts: &StartOptions) -> impl Future<Output = RuntimeResult> + Send {
        ComposeRuntime::restart(self, id, opts)
    }
}
