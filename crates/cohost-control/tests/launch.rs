//! Launch and rebuild (CTRL-STACK-002 to 005, 013, 018, 020, 033, 034, 037, 038): the removal of services derived off, the streamed
//! `up --progress json`, the readiness wait and the one-shot warnings. Ported from `stack.test.ts` and `stack-rebuild.test.ts`.
mod common;
use cohost_control::build_events::BuildEvent;
use cohost_control::compose::{
    ComposeBuilderOptions, GpuState, STACK_DEFAULTS, ServiceDerivation, StackReader, StackSettings,
};
use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput, OutputStream};
use cohost_control::provision::{BoxFuture, NoProvision, Prepared, Provisioner};
use cohost_control::runtime::ComposeRuntimeOptions;
use cohost_control::stack::{Clock, StackController, StackControllerOptions};
use common::{NoGpu, checkout_base as base, checkout_observe as observe};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
struct Call {
    file: String,
    args: Vec<String>,
    env: std::collections::BTreeMap<String, String>,
    timeout_ms: Option<u64>,
}

type Script = dyn Fn(&str, &[String], &ExecOptions) -> Result<ExecOutput, ExecError> + Send + Sync;

#[derive(Clone)]
struct Fake {
    calls: Arc<Mutex<Vec<Call>>>,
    script: Arc<Script>,
}

impl Exec for Fake {
    async fn exec(
        &self,
        file: &str,
        args: &[String],
        opts: &ExecOptions,
    ) -> Result<ExecOutput, ExecError> {
        self.calls.lock().unwrap().push(Call {
            file: file.into(),
            args: args.to_vec(),
            env: opts.env.clone(),
            timeout_ms: opts.timeout_ms,
        });
        (self.script)(file, args, opts)
    }
}

/// A clock a test moves only by sleeping.
#[derive(Default)]
struct FakeClock {
    t: AtomicU64,
    sleeps: Mutex<Vec<u64>>,
}

impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.t.load(Ordering::SeqCst)
    }
    fn sleep(&self, ms: u64) -> BoxFuture<'static, ()> {
        self.sleeps.lock().unwrap().push(ms);
        self.t.fetch_add(ms, Ordering::SeqCst);
        Box::pin(async {})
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

fn ready() -> String {
    ps(&[
        json!({"Service": "redis", "State": "running", "Health": "healthy"}),
        json!({"Service": "ollama", "State": "running"}),
        json!({"Service": "models", "State": "exited", "ExitCode": 0}),
    ])
}

fn rows(list: &[(&str, &str, &str)]) -> String {
    ps(&list
        .iter()
        .map(|(s, st, h)| json!({"Service": s, "State": st, "Health": h}))
        .collect::<Vec<_>>())
}

struct Opts {
    ps_answers: Vec<Result<String, String>>,
    /// Text `up` prints on standard error before it fails.
    up_fail: Option<String>,
    rm_fail: Option<String>,
    /// Chunks `up` prints, with their stream.
    up_output: Vec<(String, OutputStream)>,
    provision: Option<Arc<dyn Provisioner + Send + Sync>>,
    env: Vec<(&'static str, &'static str)>,
    nvidia: Arc<Mutex<bool>>,
    /// Callbacks that panic, as a bug in a caller's progress code would.
    panic_callbacks: bool,
    /// The installed layout, which pulls; the checkout layout otherwise.
    installed: bool,
    /// Text the pull prints on standard error before it fails.
    pull_fail: Option<String>,
    /// Chunks the pull prints, with their stream.
    pull_output: Vec<(String, OutputStream)>,
    /// The local images that carry the version label: each id with the label's value.
    images: Vec<(&'static str, &'static str)>,
    /// The pull is ended by its timeout.
    pull_killed: bool,
    /// Text `image ls` prints on standard error before it fails.
    image_ls_fail: Option<String>,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            ps_answers: vec![Ok(ready())],
            up_fail: None,
            rm_fail: None,
            up_output: vec![],
            provision: None,
            env: vec![("BASE", "1")],
            nvidia: Arc::new(Mutex::new(false)),
            panic_callbacks: false,
            installed: false,
            pull_fail: None,
            pull_output: vec![],
            images: vec![],
            pull_killed: false,
            image_ls_fail: None,
        }
    }
}

struct Auto;
impl StackReader for Auto {
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        Ok(Some(STACK_DEFAULTS))
    }
}

struct H<S: StackReader + Send + Sync + 'static> {
    stack: StackController<Fake, S>,
    calls: Arc<Mutex<Vec<Call>>>,
    phases: Arc<Mutex<Vec<(String, String)>>>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    clock: Arc<FakeClock>,
    cwd: tempfile::TempDir,
}

fn build_fake(o: &Opts) -> (Fake, Arc<Mutex<Vec<Call>>>) {
    let calls: Arc<Mutex<Vec<Call>>> = Default::default();
    let n = Arc::new(AtomicUsize::new(0));
    let answers = o.ps_answers.clone();
    let (up_fail, rm_fail, up_output, nvidia) = (
        o.up_fail.clone(),
        o.rm_fail.clone(),
        o.up_output.clone(),
        o.nvidia.clone(),
    );
    let (pull_fail, pull_output) = (o.pull_fail.clone(), o.pull_output.clone());
    let (images, image_ls_fail) = (o.images.clone(), o.image_ls_fail.clone());
    let pull_killed = o.pull_killed;
    let script: Arc<Script> = Arc::new(move |_file, args, opts| {
        let has = |s: &str| args.iter().any(|a| a == s);
        if args.first().map(String::as_str) == Some("info") {
            let r = if *nvidia.lock().unwrap() {
                "{\"nvidia\":{}}"
            } else {
                "{}"
            };
            return Ok(ExecOutput {
                stdout: r.into(),
                stderr: String::new(),
            });
        }
        if args.first().map(String::as_str) == Some("image") {
            let stdout = match args.get(1).map(String::as_str) {
                Some("ls") => {
                    if let Some(why) = &image_ls_fail {
                        return Err(ExecError {
                            stderr: format!("{why}\n"),
                            code: Some(1),
                            ..ExecError::new("exit 1")
                        });
                    }
                    images.iter().map(|(id, _)| format!("{id}\n")).collect()
                }
                Some("inspect") => images
                    .iter()
                    .filter(|(id, _)| args.iter().any(|a| a == id))
                    .map(|(id, v)| format!("{id} {v}\n"))
                    .collect(),
                _ => String::new(),
            };
            return Ok(ExecOutput {
                stdout,
                stderr: String::new(),
            });
        }
        if has("ps") {
            let i = n.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1);
            return match &answers[i] {
                Ok(s) => Ok(ExecOutput {
                    stdout: s.clone(),
                    stderr: String::new(),
                }),
                Err(e) => Err(ExecError {
                    stderr: e.clone(),
                    code: Some(1),
                    ..ExecError::new("exit 1")
                }),
            };
        }
        if has("pull") {
            if let Some(f) = &opts.on_output {
                for (c, s) in &pull_output {
                    f(c, *s);
                }
            }
            if pull_killed {
                if let Some(f) = &opts.on_output {
                    f(
                        "{\"id\":\"abc\",\"text\":\"Downloading\"}\n",
                        OutputStream::Stderr,
                    );
                }
                return Err(ExecError {
                    killed: true,
                    signal: Some("SIGTERM".into()),
                    ..ExecError::new("timed out")
                });
            }
            if let Some(why) = &pull_fail {
                if let Some(f) = &opts.on_output {
                    f(&format!("{why}\n"), OutputStream::Stderr);
                }
                return Err(ExecError {
                    stderr: format!("{why}\n"),
                    code: Some(1),
                    ..ExecError::new("exit 1")
                });
            }
            return Ok(ExecOutput::default());
        }
        if has("up") {
            if let Some(f) = &opts.on_output {
                for (c, s) in &up_output {
                    f(c, *s);
                }
            }
            if let Some(why) = &up_fail {
                if let Some(f) = &opts.on_output {
                    f(&format!("{why} \n"), OutputStream::Stderr);
                }
                return Err(ExecError {
                    stderr: format!(" {why} \n"),
                    code: Some(1),
                    ..ExecError::new("exit 1")
                });
            }
            return Ok(ExecOutput::default());
        }
        if has("rm")
            && let Some(f) = &rm_fail
        {
            return Err(ExecError {
                stderr: format!("{f}\n"),
                code: Some(1),
                ..ExecError::new("exit 1")
            });
        }
        Ok(ExecOutput::default())
    });
    (
        Fake {
            calls: calls.clone(),
            script,
        },
        calls,
    )
}

fn harness_with<S: StackReader + Send + Sync + 'static>(o: Opts, observe_reader: S) -> H<S> {
    let (exec, calls) = build_fake(&o);
    let cwd = tempfile::tempdir().unwrap();
    let phases: Arc<Mutex<Vec<(String, String)>>> = Default::default();
    let events: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
    let clock = Arc::new(FakeClock::default());
    let (p, e) = (phases.clone(), events.clone());
    let panic_callbacks = o.panic_callbacks;
    let files = if o.installed {
        common::shipped(cwd.path())
    } else {
        common::checkout(&cwd.path().join("ws"))
    };
    let stack = StackController::new(StackControllerOptions {
        runtime: ComposeRuntimeOptions {
            compose: ComposeBuilderOptions {
                exec: exec.clone(),
                files,
                data_dir: cwd.path().to_path_buf().join("data"),
                version: "0.0.0-test".into(),
                env: o
                    .env
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                on_path: Some(Box::new(|n, _| n == "docker")),
                observe: observe_reader,
                gpu: Some(GpuState::default()),
            },
            manifest: None,
            provision: o.provision.unwrap_or_else(|| Arc::new(NoProvision::new())),
            warn: Some(Arc::new(|_| {})),
        },
        on_phase: Some(if panic_callbacks {
            Arc::new(|_, _| panic!("a progress callback must not fail the action"))
        } else {
            Arc::new(move |k, ph| p.lock().unwrap().push((k.as_str().into(), ph.into())))
        }),
        on_output: Some(if panic_callbacks {
            Arc::new(|_, _: &BuildEvent| panic!("a progress callback must not fail the action"))
        } else {
            Arc::new(move |k, ev: &BuildEvent| {
                e.lock().unwrap().push((k.as_str().into(), ev.to_json()))
            })
        }),
        clock: Some(clock.clone()),
    });
    H {
        stack,
        calls,
        phases,
        events,
        clock,
        cwd,
    }
}

fn harness(o: Opts) -> H<NoGpu> {
    harness_with(o, NoGpu)
}

fn with(prefix: Vec<String>, rest: &[&str]) -> Vec<String> {
    prefix
        .into_iter()
        .chain(rest.iter().map(|x| x.to_string()))
        .collect()
}

fn is_up(c: &Call) -> bool {
    c.args.iter().any(|a| a == "up")
}

fn kinds(h: &[Call]) -> Vec<&'static str> {
    h.iter()
        .map(|c| {
            if c.args.first().map(String::as_str) == Some("image") {
                match c.args[1].as_str() {
                    "ls" => "image ls",
                    "inspect" => "image inspect",
                    _ => "image rm",
                }
            } else if c.args.iter().any(|a| a == "rm") {
                "rm"
            } else if c.args.iter().any(|a| a == "pull") {
                "pull"
            } else if is_up(c) {
                "up"
            } else if c.args.iter().any(|a| a == "ps") {
                "ps"
            } else {
                "?"
            }
        })
        .collect()
}

// @spec CTRL-STACK-002
#[tokio::test]
async fn launch_reports_compose_build_runs_the_streamed_up_in_start_scope_with_a_30_minute_timeout_then_waits()
 {
    let h = harness(Opts::default());
    let r = h.stack.launch().await;
    assert!(r.ok, "{:?}", r.detail);
    let calls = h.calls.lock().unwrap().clone();
    assert_eq!(calls[1].file, "docker");
    assert_eq!(
        calls[1].args,
        with(
            base(),
            &[
                "--progress",
                "json",
                "up",
                "-d",
                "--build",
                "--remove-orphans"
            ]
        )
    );
    assert_eq!(calls[1].timeout_ms, Some(30 * 60_000));
    let data = h.cwd.path().join("data").display().to_string();
    let ws = h.cwd.path().join("ws").display().to_string();
    assert_eq!(
        calls[1].env,
        [
            ("BASE", "1"),
            ("COHOST_DATA_DIR", data.as_str()),
            ("COHOST_ISOLATION", ""),
            ("COHOST_SOURCE_DIR", &ws),
            ("COHOST_VERSION", "0.0.0-test"),
            ("KOKORO_IMAGE", ""),
            ("SPEACHES_IMAGE", "")
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    );
    assert_eq!(
        *h.phases.lock().unwrap(),
        [("launch", "compose-build"), ("launch", "waiting")]
            .map(|(a, b)| (a.to_string(), b.to_string()))
    );
}

// @spec CTRL-STACK-002
#[tokio::test]
async fn a_failing_up_is_not_ok_with_its_last_text_line_cut_to_500_and_never_polls() {
    let h = harness(Opts {
        up_fail: Some("pull access denied".into()),
        ..Default::default()
    });
    let r = h.stack.launch().await;
    assert_eq!(
        (r.ok, r.detail.as_deref()),
        (false, Some("pull access denied"))
    );
    assert_eq!(
        kinds(&h.calls.lock().unwrap()),
        ["ps", "up"],
        "the probe before up, no poll after it"
    );
    assert_eq!(
        *h.phases.lock().unwrap(),
        [("launch".to_string(), "compose-build".to_string())]
    );
    let long = harness(Opts {
        up_fail: Some("z".repeat(900)),
        ..Default::default()
    });
    assert_eq!(long.stack.launch().await.detail.unwrap().len(), 500);
}

// @spec CTRL-STACK-003
#[tokio::test]
async fn launch_polls_every_2000_ms_until_every_long_running_container_is_ready() {
    let starting = rows(&[("redis", "running", "starting"), ("ollama", "running", "")]);
    let h = harness(Opts {
        ps_answers: vec![Ok(ps(&[])), Ok(starting.clone()), Ok(starting), Ok(ready())],
        ..Default::default()
    });
    let r = h.stack.launch().await;
    assert!(r.ok);
    assert_eq!(*h.clock.sleeps.lock().unwrap(), [2000, 2000]);
    let services = r.services.unwrap();
    assert_eq!(
        services
            .iter()
            .map(|c| (
                c.service.as_str(),
                c.status.as_str(),
                c.health.as_deref(),
                c.exit_code
            ))
            .collect::<Vec<_>>(),
        [
            ("redis", "running", Some("healthy"), None),
            ("ollama", "running", None, None),
            ("models", "exited", None, Some(0))
        ]
    );
}

// @spec CTRL-STACK-003
#[tokio::test]
async fn the_one_shots_are_not_waited_for() {
    let h = harness(Opts {
        ps_answers: vec![Ok(rows(&[
            ("redis", "running", "healthy"),
            ("models", "running", ""),
            ("consolidate", "created", ""),
            ("reembed", "exited", ""),
            ("reflect", "exited", ""),
        ]))],
        ..Default::default()
    });
    assert!(h.stack.launch().await.ok);
    assert!(h.clock.sleeps.lock().unwrap().is_empty());
}

// @spec CTRL-STACK-004
#[tokio::test]
async fn not_ready_after_180_seconds_names_each_container_and_stops_nothing() {
    let bad = rows(&[
        ("redis", "running", "healthy"),
        ("cortex", "running", "starting"),
        ("tts", "restarting", ""),
    ]);
    let h = harness(Opts {
        ps_answers: vec![Ok(bad)],
        ..Default::default()
    });
    let r = h.stack.launch().await;
    assert!(!r.ok);
    let d = r.detail.unwrap();
    assert!(d.starts_with("not ready after 180s: "), "{d}");
    assert!(
        d.contains("cortex (running, starting)")
            && d.contains("tts (restarting)")
            && !d.contains("redis"),
        "{d}"
    );
    assert_eq!(r.services.unwrap().len(), 3);
    let t = h.clock.now_ms();
    assert!((180_000..190_000).contains(&t), "{t}");
    assert!(h.calls.lock().unwrap().iter().all(|c| {
        !c.args
            .iter()
            .any(|a| ["stop", "down", "rm", "restart"].contains(&a.as_str()))
    }));
}

// @spec CTRL-STACK-004
#[tokio::test]
async fn docker_becoming_unavailable_while_waiting_fails_with_the_probes_detail() {
    let h = harness(Opts {
        ps_answers: vec![
            Ok(rows(&[("redis", "running", "starting")])),
            Err("daemon gone".into()),
        ],
        ..Default::default()
    });
    let r = h.stack.launch().await;
    assert!(!r.ok);
    assert_eq!(
        r.detail.as_deref(),
        Some("docker unavailable while waiting: daemon gone")
    );
}

// @spec CTRL-STACK-005
#[tokio::test]
async fn a_one_shot_that_exited_non_zero_is_appended_to_the_detail_and_ok_is_unchanged() {
    let exit2 = ps(&[
        json!({"Service": "redis", "State": "running", "Health": "healthy"}),
        json!({"Service": "models", "State": "exited", "ExitCode": 2}),
    ]);
    let r = harness(Opts {
        ps_answers: vec![Ok(exit2)],
        ..Default::default()
    })
    .stack
    .launch()
    .await;
    assert_eq!((r.ok, r.detail.as_deref()), (true, Some("models exited 2")));
    let slow = ps(&[
        json!({"Service": "cortex", "State": "running", "Health": "starting"}),
        json!({"Service": "models", "State": "exited", "ExitCode": 1}),
    ]);
    let f = harness(Opts {
        ps_answers: vec![Ok(slow)],
        ..Default::default()
    })
    .stack
    .launch()
    .await;
    assert!(!f.ok);
    let d = f.detail.unwrap();
    assert!(
        d.contains("cortex (running, starting)")
            && d.ends_with("models exited 1")
            && d.contains("; "),
        "{d}"
    );
}

fn derivation(list: &[(&'static str, bool, &str)]) -> Vec<ServiceDerivation> {
    list.iter()
        .map(|(s, on, why)| ServiceDerivation {
            service: s,
            on: *on,
            reason: (!on).then(|| why.to_string()),
        })
        .collect()
}

fn plan_with(derivation: Vec<ServiceDerivation>) -> Arc<dyn Provisioner + Send + Sync> {
    let mut plan = NoProvision::new().0;
    plan.derivation = derivation;
    Arc::new(NoProvision(plan))
}

// @spec CTRL-STACK-002, CTRL-STACK-032
#[tokio::test]
async fn an_engine_server_the_settings_derive_on_starts_through_its_profile_flag_and_compose_profiles_changes_nothing()
 {
    for ambient in [
        None,
        Some("pocket"),
        Some("eyes,ears,mouth,discord,pocket,nemotron,kyutai"),
    ] {
        let mut env = vec![("BASE", "1")];
        if let Some(a) = ambient {
            env.push(("COMPOSE_PROFILES", a));
        }
        let provision = plan_with(derivation(&[
            ("ears", true, ""),
            ("tts-pocket", true, ""),
            ("stt-nemotron", true, ""),
            (
                "stt-kyutai",
                false,
                "ears.stt_engine is nemotron, not kyutai",
            ),
        ]));
        let h = harness(Opts {
            env,
            provision: Some(provision),
            ..Default::default()
        });
        assert!(h.stack.launch().await.ok);
        let calls = h.calls.lock().unwrap().clone();
        let up = calls.iter().find(|c| is_up(c)).unwrap();
        assert_eq!(
            up.args,
            with(
                base(),
                &[
                    "--profile",
                    "ears",
                    "--profile",
                    "pocket",
                    "--profile",
                    "nemotron",
                    "--progress",
                    "json",
                    "up",
                    "-d",
                    "--build",
                    "--remove-orphans"
                ]
            ),
            "COMPOSE_PROFILES={ambient:?}"
        );
        assert!(!up.env.contains_key("COMPOSE_PROFILES"));
    }
}

fn off_engines() -> Arc<dyn Provisioner + Send + Sync> {
    plan_with(derivation(&[
        ("eyes", false, "vision.enabled is false"),
        ("ears", true, ""),
        ("tts-pocket", false, "voice.engine is kokoro, not pocket"),
        ("stt-kyutai", false, "x"),
    ]))
}

// @spec CTRL-STACK-034, CTRL-STACK-018
#[tokio::test]
async fn before_up_the_containers_of_services_derived_off_are_removed_in_manifest_order_in_observe_scope()
 {
    let present = rows(&[
        ("redis", "running", "healthy"),
        ("tts-pocket", "running", ""),
        ("eyes", "exited", ""),
        ("ears", "running", ""),
    ]);
    let h = harness(Opts {
        ps_answers: vec![Ok(present), Ok(ready())],
        provision: Some(off_engines()),
        ..Default::default()
    });
    assert!(h.stack.launch().await.ok);
    let calls = h.calls.lock().unwrap().clone();
    assert_eq!(&kinds(&calls)[..3], ["ps", "rm", "up"]);
    assert_eq!(
        calls[1].args,
        with(
            observe(),
            &["rm", "--stop", "--force", "eyes", "tts-pocket"]
        )
    );
    assert_eq!(calls[1].timeout_ms, Some(120_000));
    assert_eq!(
        h.phases
            .lock()
            .unwrap()
            .iter()
            .map(|(_, p)| p.as_str())
            .collect::<Vec<_>>(),
        ["removing", "compose-build", "waiting"]
    );
    let none = harness(Opts {
        ps_answers: vec![Ok(ready())],
        provision: Some(off_engines()),
        ..Default::default()
    });
    assert!(none.stack.launch().await.ok);
    assert!(
        !none
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.args.iter().any(|a| a == "rm")),
        "nothing to remove: no rm"
    );
    assert!(
        !none
            .phases
            .lock()
            .unwrap()
            .iter()
            .any(|(_, p)| p == "removing")
    );
}

/// Counts the reads that reach each hook.
struct CountingHooks(Mutex<Vec<&'static str>>);

impl cohost_control::stack::StatusHooks for CountingHooks {
    fn observed<'a>(
        &'a self,
        read: BoxFuture<'a, cohost_control::stack::StackStatus>,
    ) -> BoxFuture<'a, cohost_control::stack::StackStatus> {
        self.0.lock().unwrap().push("observed");
        read
    }
    fn exclusive<'a>(
        &'a self,
        read: BoxFuture<'a, cohost_control::stack::StackStatus>,
    ) -> BoxFuture<'a, cohost_control::stack::StackStatus> {
        self.0.lock().unwrap().push("exclusive");
        read
    }
}

// @spec CTRL-STACK-058, CTRL-STACK-034
#[tokio::test]
async fn in_a_whole_launch_the_removal_probe_reaches_no_hook_and_each_read_of_the_readiness_wait_goes_through_observed()
 {
    let present = rows(&[("redis", "running", "healthy"), ("eyes", "exited", "")]);
    let starting = rows(&[("redis", "running", "starting"), ("ollama", "running", "")]);
    let h = harness(Opts {
        ps_answers: vec![Ok(present), Ok(starting), Ok(ready())],
        provision: Some(off_engines()),
        ..Default::default()
    });
    let hooks = Arc::new(CountingHooks(Mutex::default()));
    let stack = h.stack.with_status_hooks(hooks.clone());
    assert!(stack.launch().await.ok);
    let calls = h.calls.lock().unwrap().clone();
    assert_eq!(kinds(&calls), ["ps", "rm", "up", "ps", "ps"]);
    // Three plain reads in all: the removal probe (not observed) and the wait's two (observed).
    assert_eq!(*hooks.0.lock().unwrap(), ["observed", "observed"]);
}

struct CountingProvision {
    inner: Arc<dyn Provisioner + Send + Sync>,
    delivered: Arc<AtomicUsize>,
}

impl Provisioner for CountingProvision {
    fn before(&self) -> BoxFuture<'_, Result<Prepared, String>> {
        let delivered = self.delivered.clone();
        let inner = self.inner.before();
        Box::pin(async move {
            let b = inner.await?;
            Ok(Prepared::new(b.plan.clone(), move |_| {
                delivered.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { cohost_control::controller::RuntimeResult::ok() })
            }))
        })
    }
}

// @spec CTRL-STACK-034
#[tokio::test]
async fn a_failed_removal_or_a_probe_that_finds_docker_unavailable_fails_the_launch_and_delivers_nothing()
 {
    let delivered = Arc::new(AtomicUsize::new(0));
    let provision = || -> Arc<dyn Provisioner + Send + Sync> {
        Arc::new(CountingProvision {
            inner: off_engines(),
            delivered: delivered.clone(),
        })
    };
    let h = harness(Opts {
        ps_answers: vec![Ok(rows(&[("eyes", "running", "")]))],
        rm_fail: Some("some line\nError response from daemon: busy".into()),
        provision: Some(provision()),
        ..Default::default()
    });
    let r = h.stack.launch().await;
    assert!(!r.ok);
    let d = r.detail.unwrap();
    assert!(
        d.contains("eyes") && d.contains("Error response from daemon: busy"),
        "{d}"
    );
    assert!(!h.calls.lock().unwrap().iter().any(is_up));
    let down = harness(Opts {
        ps_answers: vec![Err("daemon gone".into())],
        provision: Some(provision()),
        ..Default::default()
    });
    let d = down.stack.launch().await.detail.unwrap();
    assert!(
        d.contains("daemon gone") && d.contains("eyes, tts-pocket, stt-kyutai"),
        "{d}"
    );
    assert!(!down.calls.lock().unwrap().iter().any(is_up));
    assert_eq!(delivered.load(Ordering::SeqCst), 0);
}

// @spec CTRL-STACK-033
#[tokio::test]
async fn launch_and_rebuild_detect_the_gpu_again_under_auto_and_other_commands_reuse_the_last_result()
 {
    let nvidia = Arc::new(Mutex::new(true));
    let mut plan = NoProvision::new().0;
    plan.stack = STACK_DEFAULTS;
    let h = harness_with(
        Opts {
            nvidia: nvidia.clone(),
            provision: Some(Arc::new(NoProvision(plan))),
            ..Default::default()
        },
        Auto,
    );
    let infos = |h: &H<Auto>| {
        h.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.args.first().map(String::as_str) == Some("info"))
            .count()
    };
    h.stack.status().await;
    h.stack.status().await;
    assert_eq!(infos(&h), 1, "detected once, then reused");
    *nvidia.lock().unwrap() = false;
    h.stack.launch().await;
    assert_eq!(infos(&h), 2, "a launch detects again");
    let calls = h.calls.lock().unwrap().clone();
    assert!(
        !calls
            .iter()
            .find(|c| is_up(c))
            .unwrap()
            .args
            .iter()
            .any(|a| a == "docker-compose.gpu.yml"),
        "the launch uses its fresh detection"
    );
    *nvidia.lock().unwrap() = true;
    h.stack.rebuild().await;
    assert_eq!(infos(&h), 3, "a rebuild detects again");
    assert!(
        h.calls
            .lock()
            .unwrap()
            .iter()
            .rfind(|c| is_up(c))
            .unwrap()
            .args
            .iter()
            .any(|a| a == "docker-compose.gpu.yml")
    );
}

// @spec CTRL-STACK-037
#[tokio::test]
async fn a_dot_env_in_the_runtime_copy_fails_every_action_with_exactly_the_detail_running_nothing()
{
    let h = harness(Opts {
        installed: true,
        ..Default::default()
    });
    let runtime = common::runtime_of(&h.cwd.path().join("data"));
    std::fs::create_dir_all(&runtime).unwrap();
    let env_file = runtime.join(".env");
    std::fs::write(&env_file, "COMPOSE_PROFILES=eyes\n").unwrap();
    let detail = format!(
        "{} exists: cohost reads no .env and Compose would apply it; delete it",
        env_file.display()
    );
    let st = h.stack.status().await;
    assert_eq!(
        (st.docker.ok, st.docker.detail.as_deref()),
        (false, Some(detail.as_str()))
    );
    for r in [
        h.stack.launch().await,
        h.stack.rebuild().await,
        h.stack.stop_all().await,
    ] {
        assert_eq!((r.ok, r.detail.as_deref()), (false, Some(detail.as_str())));
    }
    let c = h.stack.consolidate().await;
    assert_eq!((c.ok, c.detail.as_deref()), (false, Some(detail.as_str())));
    assert!(h.calls.lock().unwrap().is_empty(), "nothing ran");
}

// @spec CTRL-STACK-013
#[tokio::test]
async fn rebuild_reports_compose_build_runs_the_same_up_with_the_launch_timeout_and_waits_like_launch()
 {
    let h = harness(Opts::default());
    let r = h.stack.rebuild().await;
    assert!(r.ok);
    let calls = h.calls.lock().unwrap().clone();
    let up = calls.iter().find(|c| is_up(c)).unwrap();
    assert_eq!(
        up.args,
        with(
            base(),
            &[
                "--progress",
                "json",
                "up",
                "-d",
                "--build",
                "--remove-orphans"
            ]
        )
    );
    assert_eq!(up.timeout_ms, Some(30 * 60_000));
    assert_eq!(
        *h.phases.lock().unwrap(),
        [("rebuild", "compose-build"), ("rebuild", "waiting")]
            .map(|(a, b)| (a.to_string(), b.to_string()))
    );
    assert_eq!(r.services.unwrap().len(), 3);
}

// @spec CTRL-STACK-013
#[tokio::test]
async fn rebuild_that_fails_to_build_reports_its_last_text_line_and_launch_runs_the_same_command() {
    let h = harness(Opts {
        up_fail: Some("build failed  ".into()),
        ..Default::default()
    });
    let r = h.stack.rebuild().await;
    assert_eq!((r.ok, r.detail.as_deref()), (false, Some("build failed")));
    let up_of = |h: &H<NoGpu>| {
        h.calls
            .lock()
            .unwrap()
            .iter()
            .find(|c| is_up(c))
            .unwrap()
            .args
            .clone()
    };
    let launch = harness(Opts::default());
    launch.stack.launch().await;
    assert_eq!(up_of(&launch), up_of(&h));
}

// ---- the streamed output

fn chunk(text: &str, stream: OutputStream) -> (String, OutputStream) {
    (text.to_string(), stream)
}

// @spec CTRL-STACK-020, CTRL-STACK-039
#[tokio::test]
async fn each_line_of_the_up_reaches_the_output_callback_decoded_in_the_order_received() {
    let up_output = vec![
        chunk(
            "{\"vertexes\":[{\"digest\":\"d\",\"name\":\"[voice 1/2] FROM x\"}]}\n{\"stat",
            OutputStream::Stdout,
        ),
        chunk(
            "{\"id\":\"Image cohost-voice\",\"status\":\"Working\",\"text\":\"Building\"}\n",
            OutputStream::Stderr,
        ),
        chunk("uses\":[]}\nplain text   \n\n", OutputStream::Stdout),
    ];
    let h = harness(Opts {
        up_output,
        ..Default::default()
    });
    assert!(h.stack.launch().await.ok);
    let events = h.events.lock().unwrap().clone();
    assert_eq!(
        events.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        ["launch"; 4]
    );
    let types: Vec<_> = events
        .iter()
        .map(|(_, e)| e["type"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        types,
        ["solve", "compose", "solve", "text"],
        "a partial stdout line is held until its end, and is never joined to a stderr line"
    );
    assert_eq!(
        events[3].1,
        json!({"type": "text", "stream": "stdout", "line": "plain text"})
    );
}

// @spec CTRL-STACK-038
#[tokio::test]
async fn a_partial_last_line_is_flushed_when_the_up_ends_and_an_over_long_line_is_dropped_naming_its_length()
 {
    let big = 1_048_576 + 10;
    let up_output = vec![
        chunk(&"x".repeat(600_000), OutputStream::Stdout),
        chunk(
            &format!("{}\nnext\n", "x".repeat(big - 600_000)),
            OutputStream::Stdout,
        ),
        chunk("tail without newline", OutputStream::Stderr),
    ];
    let h = harness(Opts {
        up_output,
        ..Default::default()
    });
    assert!(h.stack.launch().await.ok);
    let events: Vec<Value> = h
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|(_, e)| e.clone())
        .collect();
    assert_eq!(
        events[0],
        json!({"type": "text", "stream": "stdout", "line": format!("[output line of {big} characters dropped]")})
    );
    assert_eq!(
        events[1],
        json!({"type": "text", "stream": "stdout", "line": "next"})
    );
    assert_eq!(
        events[2],
        json!({"type": "text", "stream": "stderr", "line": "tail without newline"})
    );
}

// @spec CTRL-STACK-002
#[tokio::test]
async fn a_failed_up_reports_the_last_line_of_composes_error_message_before_any_text_line() {
    let msg = "failed to solve: process did not complete\\nerror: boom";
    let up_output = vec![
        chunk("a text line first\n", OutputStream::Stderr),
        chunk(
            &format!("{{\"error\":true,\"message\":\"{msg}\"}}\n"),
            OutputStream::Stderr,
        ),
        chunk("a later text line\n", OutputStream::Stderr),
    ];
    let h = harness(Opts {
        up_output,
        up_fail: Some("exit".into()),
        ..Default::default()
    });
    let r = h.stack.launch().await;
    assert_eq!((r.ok, r.detail.as_deref()), (false, Some("error: boom")));
}

// @spec CTRL-STACK-020
#[tokio::test]
async fn stop_all_restart_all_and_consolidate_run_no_command_with_an_output_callback() {
    let seen_output = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let seen = seen_output.clone();
    let script: Arc<Script> = Arc::new(move |_f, args, opts| {
        if opts.on_output.is_some() {
            seen.lock().unwrap().push(args.to_vec());
        }
        let out = if args.iter().any(|a| a == "ps") && !args.iter().any(|a| a == "-q") {
            ps(&[json!({"Service": "cortex", "State": "running"})])
        } else if args[0] == "wait" {
            "0\n".into()
        } else {
            String::new()
        };
        Ok(ExecOutput {
            stdout: out,
            stderr: String::new(),
        })
    });
    let exec = Fake {
        calls: Default::default(),
        script,
    };
    let cwd = tempfile::tempdir().unwrap();
    let heard = Arc::new(AtomicUsize::new(0));
    let hh = heard.clone();
    let stack = StackController::new(StackControllerOptions {
        runtime: ComposeRuntimeOptions {
            compose: ComposeBuilderOptions {
                exec: exec.clone(),
                files: common::shipped(cwd.path()),
                data_dir: cwd.path().to_path_buf().join("data"),
                version: "0.0.0-test".into(),
                env: Default::default(),
                on_path: Some(Box::new(|n, _| n == "docker")),
                observe: NoGpu,
                gpu: Some(GpuState::default()),
            },
            manifest: None,
            provision: Arc::new(NoProvision::new()),
            warn: Some(Arc::new(|_| {})),
        },
        on_phase: None,
        on_output: Some(Arc::new(move |_k, _e| {
            hh.fetch_add(1, Ordering::SeqCst);
        })),
        clock: None,
    });
    assert!(stack.stop_all().await.ok);
    struct Restart;
    impl cohost_control::stack::RestartUnit for Restart {
        async fn restart_unit(&self, _id: &str) -> cohost_control::controller::ControlResult {
            cohost_control::controller::ControlResult {
                ok: true,
                detail: None,
                refused: None,
            }
        }
    }
    stack.restart_all(&Restart).await;
    stack.consolidate().await;
    assert!(
        seen_output.lock().unwrap().is_empty(),
        "{:?}",
        seen_output.lock().unwrap()
    );
    assert_eq!(heard.load(Ordering::SeqCst), 0);
}

// @spec CTRL-STACK-009
#[tokio::test]
async fn consolidate_runs_the_fixed_one_shot_through_the_runtime_with_the_running_phase() {
    let h = harness(Opts::default());
    let r = h.stack.consolidate().await;
    assert!(r.ok);
    assert_eq!(
        *h.phases.lock().unwrap(),
        [("consolidate".to_string(), "running".to_string())]
    );
    let calls = h.calls.lock().unwrap().clone();
    let run = calls
        .iter()
        .find(|c| c.args.iter().any(|a| a == "run"))
        .unwrap();
    assert!(run.args.iter().any(|a| a == "consolidate") && run.args.iter().any(|a| a == "--rm"));
}

// @spec CTRL-STACK-059
#[tokio::test]
async fn each_one_shot_reports_running_under_its_own_kind_and_runs_the_runtimes_one_shot_of_that_name()
 {
    for kind in ["consolidate", "reembed", "reflect"] {
        let h = harness(Opts::default());
        let r = match kind {
            "consolidate" => h.stack.consolidate().await,
            "reembed" => h.stack.reembed().await,
            _ => h.stack.reflect().await,
        };
        assert!(r.ok, "{kind}: {:?}", r.detail);
        assert_eq!(
            *h.phases.lock().unwrap(),
            [(kind.to_string(), "running".to_string())]
        );
        let calls = h.calls.lock().unwrap().clone();
        let runs: Vec<_> = calls
            .iter()
            .filter(|c| c.args.iter().any(|a| a == "run"))
            .collect();
        assert_eq!(runs.len(), 1, "{kind}");
        assert_eq!(runs[0].args.last().map(String::as_str), Some(kind));
        assert!(runs[0].args.iter().any(|a| a == "--rm"));
    }
}

// @spec CTRL-STACK-060
#[test]
fn the_one_shots_are_models_consolidate_reembed_and_reflect() {
    assert_eq!(
        cohost_control::stack::ONE_SHOTS,
        ["models", "consolidate", "reembed", "reflect"]
    );
}

// @spec CTRL-STACK-020
#[tokio::test]
async fn a_callback_that_panics_does_not_fail_the_action_or_hide_later_lines() {
    let ok = harness(Opts {
        panic_callbacks: true,
        up_output: vec![
            chunk("one\ntwo\n", OutputStream::Stdout),
            chunk("partial", OutputStream::Stderr),
        ],
        ..Default::default()
    });
    let r = ok.stack.launch().await;
    assert!(r.ok, "{:?}", r.detail);
    // Every line still reaches the failure detail's bookkeeping: the last compose-error message wins, as it would without a panic.
    let msg = "failed to solve: x\\nerror: the last line";
    let up_output = vec![
        chunk("line one\n", OutputStream::Stderr),
        chunk(
            &format!("{{\"error\":true,\"message\":\"{msg}\"}}\nafter\nlast partial"),
            OutputStream::Stderr,
        ),
    ];
    let failing = harness(Opts {
        panic_callbacks: true,
        up_output,
        up_fail: Some("exit".into()),
        ..Default::default()
    });
    let r = failing.stack.rebuild().await;
    assert!(!r.ok);
    assert_eq!(r.detail.as_deref(), Some("error: the last line"));
    assert!(
        failing.stack.stop_all().await.ok,
        "the other actions report phases too"
    );
}

// ---- the installed layout

fn installed() -> Opts {
    Opts {
        installed: true,
        ..Default::default()
    }
}

fn installed_prefix() -> Vec<String> {
    common::base()
}

// @spec CTRL-STACK-065, CTRL-STACK-002
#[tokio::test]
async fn an_installed_launch_pulls_what_is_missing_then_runs_up_without_build() {
    let h = harness(installed());
    let r = h.stack.launch().await;
    assert!(r.ok, "{:?}", r.detail);
    let calls = h.calls.lock().unwrap().clone();
    assert_eq!(kinds(&calls)[..3], ["ps", "pull", "up"]);
    assert_eq!(
        calls[1].args,
        with(
            installed_prefix(),
            &[
                "--progress",
                "json",
                "pull",
                "--ignore-buildable",
                "--policy",
                "missing"
            ]
        )
    );
    assert_eq!(calls[1].timeout_ms, Some(6 * 60 * 60_000));
    assert_eq!(calls[2].timeout_ms, Some(30 * 60_000));
    assert_eq!(
        calls[2].args,
        with(
            installed_prefix(),
            &["--progress", "json", "up", "-d", "--remove-orphans"]
        )
    );
    assert!(!calls[1].env.contains_key("COHOST_SOURCE_DIR"));
    assert_eq!(
        *h.phases.lock().unwrap(),
        [
            ("launch", "pulling"),
            ("launch", "compose-build"),
            ("launch", "waiting")
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
}

// @spec CTRL-STACK-065
#[tokio::test]
async fn a_checkout_launch_runs_no_pull() {
    let h = harness(Opts::default());
    assert!(h.stack.launch().await.ok);
    assert!(!kinds(&h.calls.lock().unwrap()).contains(&"pull"));
    assert!(!h.phases.lock().unwrap().iter().any(|(_, p)| p == "pulling"));
}

// @spec CTRL-STACK-065, CTRL-STACK-002
#[tokio::test]
async fn a_failing_pull_is_not_ok_with_its_compose_error_and_runs_no_up() {
    let h = harness(Opts {
        pull_output: vec![chunk(
            "{\"error\":true,\"message\":\"denied\\nmanifest unknown \"}\n",
            OutputStream::Stderr,
        )],
        pull_fail: Some("exit".into()),
        ..installed()
    });
    let r = h.stack.launch().await;
    assert_eq!(
        (r.ok, r.detail.as_deref()),
        (false, Some("manifest unknown"))
    );
    assert_eq!(kinds(&h.calls.lock().unwrap()), ["ps", "pull"]);
}

// @spec CTRL-STACK-066
#[tokio::test]
async fn an_installed_rebuild_pulls_every_image_again_then_builds_the_engines_with_up() {
    let h = harness(installed());
    assert!(h.stack.rebuild().await.ok);
    let calls = h.calls.lock().unwrap().clone();
    let pull = calls
        .iter()
        .find(|c| c.args.iter().any(|a| a == "pull"))
        .unwrap();
    assert_eq!(
        pull.args,
        with(
            installed_prefix(),
            &[
                "--progress",
                "json",
                "pull",
                "--ignore-buildable",
                "--policy",
                "always"
            ]
        )
    );
    assert_eq!(pull.timeout_ms, Some(6 * 60 * 60_000));
    let up = calls.iter().find(|c| is_up(c)).unwrap();
    assert_eq!(
        up.args,
        with(
            installed_prefix(),
            &[
                "--progress",
                "json",
                "up",
                "-d",
                "--build",
                "--remove-orphans"
            ]
        )
    );
    assert_eq!(
        *h.phases.lock().unwrap(),
        [
            ("rebuild", "pulling"),
            ("rebuild", "compose-build"),
            ("rebuild", "waiting")
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
}

// @spec CTRL-STACK-020, CTRL-STACK-038, CTRL-STACK-039
#[tokio::test]
async fn each_line_of_the_pull_reaches_the_output_callback_decoded_and_an_overlong_one_is_dropped()
{
    let long = "x".repeat(1_048_577);
    let h = harness(Opts {
        pull_output: vec![
            chunk(
                "{\"id\":\"Image ghcr.io/o/cohost-chat:1.0.0\",\"status\":\"Working\",",
                OutputStream::Stderr,
            ),
            chunk("\"text\":\"Pulling\"}\r\nplain\n", OutputStream::Stderr),
            chunk("out\n", OutputStream::Stdout),
            chunk(&long, OutputStream::Stderr),
        ],
        ..installed()
    });
    assert!(h.stack.launch().await.ok);
    let events = h.events.lock().unwrap().clone();
    assert_eq!(
        events,
        [
            json!({"type": "compose", "id": "Image ghcr.io/o/cohost-chat:1.0.0", "status": "Working", "text": "Pulling"}),
            json!({"type": "text", "stream": "stderr", "line": "plain"}),
            json!({"type": "text", "stream": "stdout", "line": "out"}),
            json!({"type": "text", "stream": "stderr", "line": "[output line of 1048577 characters dropped]"}),
        ]
        .into_iter()
        .map(|e| ("launch".to_string(), e))
        .collect::<Vec<_>>()
    );
}

// ---- what an update leaves behind

fn image_calls(h: &[Call]) -> Vec<Vec<String>> {
    h.iter()
        .filter(|c| c.args.first().map(String::as_str) == Some("image"))
        .map(|c| c.args.clone())
        .collect()
}

const OLD_A: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const OLD_B: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
const OURS: &str = "sha256:3333333333333333333333333333333333333333333333333333333333333333";

// @spec CTRL-STACK-070
#[tokio::test]
async fn a_ready_installed_launch_removes_the_images_labelled_with_another_version_without_force() {
    let h = harness(Opts {
        images: vec![
            (OLD_A, "0.0.0-edge.1"),
            (OURS, "0.0.0-test"),
            (OLD_B, "0.1.0"),
        ],
        ..installed()
    });
    let r = h.stack.launch().await;
    assert!(r.ok, "{:?}", r.detail);
    let calls = h.calls.lock().unwrap().clone();
    let k = kinds(&calls);
    assert_eq!(k[k.len() - 3..], ["image ls", "image inspect", "image rm"]);
    assert!(k.iter().position(|x| *x == "up") < k.iter().position(|x| *x == "image ls"));
    let image = image_calls(&calls);
    assert_eq!(
        image[0],
        [
            "image",
            "ls",
            "--quiet",
            "--no-trunc",
            "--filter",
            "label=dev.codercoco.cohost.version"
        ]
    );
    assert_eq!(
        image[1],
        [
            "image",
            "inspect",
            "--format",
            "{{.Id}} {{index .Config.Labels \"dev.codercoco.cohost.version\"}}",
            OLD_A,
            OURS,
            OLD_B
        ]
    );
    assert_eq!(image[2], ["image", "rm", OLD_A, OLD_B]);
    for c in calls.iter().filter(|c| c.args[0] == "image") {
        assert_eq!(c.file, "docker");
        assert_eq!(c.timeout_ms, Some(120_000));
        assert_eq!(c.env.get("BASE").map(String::as_str), Some("1"));
    }
}

// @spec CTRL-STACK-070
#[tokio::test]
async fn an_installed_rebuild_removes_them_too_and_one_listed_twice_is_named_once() {
    let h = harness(Opts {
        images: vec![(OLD_A, "0.0.0-edge.1"), (OLD_A, "0.0.0-edge.1")],
        ..installed()
    });
    assert!(h.stack.rebuild().await.ok);
    let image = image_calls(&h.calls.lock().unwrap());
    assert_eq!(image.last().unwrap(), &["image", "rm", OLD_A]);
}

// @spec CTRL-STACK-070
#[tokio::test]
async fn nothing_is_removed_when_every_labelled_image_is_this_version_or_none_exists() {
    let h = harness(Opts {
        images: vec![(OURS, "0.0.0-test")],
        ..installed()
    });
    assert!(h.stack.launch().await.ok);
    let k = kinds(&h.calls.lock().unwrap())
        .into_iter()
        .filter(|x| x.starts_with("image"))
        .collect::<Vec<_>>();
    assert_eq!(k, ["image ls", "image inspect"]);
    let h = harness(installed());
    assert!(h.stack.launch().await.ok);
    let k = kinds(&h.calls.lock().unwrap())
        .into_iter()
        .filter(|x| x.starts_with("image"))
        .collect::<Vec<_>>();
    assert_eq!(k, ["image ls"]);
}

// @spec CTRL-STACK-070
#[tokio::test]
async fn a_checkout_launch_and_a_launch_that_is_not_ready_remove_no_image() {
    let h = harness(Opts {
        images: vec![(OLD_A, "0.0.0-edge.1")],
        ..Default::default()
    });
    assert!(h.stack.launch().await.ok);
    assert!(image_calls(&h.calls.lock().unwrap()).is_empty());
    let h = harness(Opts {
        images: vec![(OLD_A, "0.0.0-edge.1")],
        up_fail: Some("boom".into()),
        ..installed()
    });
    assert!(!h.stack.launch().await.ok);
    assert!(image_calls(&h.calls.lock().unwrap()).is_empty());
}

// @spec CTRL-STACK-070
#[tokio::test]
async fn a_failed_listing_or_a_refused_removal_leaves_the_launch_ok() {
    let h = harness(Opts {
        image_ls_fail: Some("daemon gone".into()),
        ..installed()
    });
    let r = h.stack.launch().await;
    assert!(r.ok, "{:?}", r.detail);
    assert_eq!(image_calls(&h.calls.lock().unwrap()).len(), 1);
    // `rm_fail` fails every command with an `rm` argument: Docker refusing an image that a container uses.
    let h = harness(Opts {
        images: vec![(OLD_A, "0.0.0-edge.1")],
        rm_fail: Some("conflict: image is being used by stopped container".into()),
        ..installed()
    });
    let r = h.stack.launch().await;
    assert!(r.ok, "{:?}", r.detail);
    assert_eq!(r.detail, None);
}

// @spec CTRL-STACK-071
#[tokio::test]
async fn a_ready_installed_launch_removes_the_runtime_copies_of_other_versions_and_keeps_its_own_and_the_checkout_one()
 {
    let h = harness(installed());
    let runtime = h.cwd.path().join("data").join("runtime");
    for d in ["0.0.0-edge.1/docker/stt-kyutai", "checkout", "0.1.0"] {
        std::fs::create_dir_all(runtime.join(d)).unwrap();
    }
    std::fs::write(runtime.join("0.0.0-edge.1/docker-compose.yml"), "x").unwrap();
    std::fs::write(runtime.join("a-file"), "x").unwrap();
    assert!(h.stack.launch().await.ok);
    let mut left: Vec<String> = std::fs::read_dir(&runtime)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["0.0.0-test", "a-file", "checkout"]);
    assert!(runtime.join("0.0.0-test/docker-compose.yml").exists());
}

// @spec CTRL-STACK-071
#[tokio::test]
async fn a_checkout_launch_removes_no_runtime_copy() {
    let h = harness(Opts::default());
    let runtime = h.cwd.path().join("data").join("runtime");
    std::fs::create_dir_all(runtime.join("0.1.0")).unwrap();
    assert!(h.stack.launch().await.ok);
    assert!(runtime.join("0.1.0").exists());
}

// @spec CTRL-STACK-065
#[tokio::test]
async fn a_pull_its_timeout_ended_says_to_launch_again_and_runs_no_up() {
    let h = harness(Opts {
        pull_killed: true,
        ..installed()
    });
    let r = h.stack.launch().await;
    assert_eq!(
        (r.ok, r.detail.as_deref()),
        (
            false,
            Some(
                "the images did not finish downloading in 6 hours; press Launch again and the download carries on from the layers it already has"
            )
        )
    );
    assert_eq!(kinds(&h.calls.lock().unwrap()), ["ps", "pull"]);
}

// @spec CTRL-STACK-072
#[tokio::test]
async fn an_up_that_fails_on_a_taken_port_leads_its_detail_with_the_port() {
    for (said, port) in [
        (
            "Error response from daemon: failed to set up container networking: driver failed programming external connectivity on endpoint cohost-ollama-1 (0f3a): Bind for 127.0.0.1:11434 failed: port is already allocated",
            "11434",
        ),
        (
            "Error response from daemon: ports are not available: exposing port TCP 127.0.0.1:5432 -> 127.0.0.1:0: listen tcp4 127.0.0.1:5432: bind: address already in use",
            "5432",
        ),
    ] {
        let h = harness(Opts {
            up_fail: Some(said.into()),
            ..installed()
        });
        let r = h.stack.launch().await;
        assert!(!r.ok);
        assert_eq!(
            r.detail.unwrap(),
            format!(
                "port {port} on this machine is already in use, so a cohost container cannot start; stop the program that uses it and press Launch again. Docker said: {said}"
            )
        );
    }
}

// @spec CTRL-STACK-072
#[tokio::test]
async fn a_taken_port_detail_is_cut_to_500_units_and_another_failure_is_unchanged() {
    let long = format!(
        "Bind for 0.0.0.0:8000 failed: port is already allocated {}",
        "x".repeat(600)
    );
    let h = harness(Opts {
        up_fail: Some(long),
        ..Default::default()
    });
    let d = h.stack.launch().await.detail.unwrap();
    assert!(d.starts_with("port 8000 on this machine is already in use"));
    assert_eq!(d.encode_utf16().count(), 500);
    let h = harness(Opts {
        up_fail: Some("no space left on device".into()),
        ..Default::default()
    });
    assert_eq!(
        h.stack.launch().await.detail.as_deref(),
        Some("no space left on device")
    );
}
