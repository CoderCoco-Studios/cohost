//! The controller's guards and orchestration (CTRL-GUARD-*). Ported from `packages/control/test/controller.test.ts`.
use cohost_control::controller::{
    ActionOptions, Audit, ControllerOptions, GroupResetter, LifecycleAction, LifecycleRecord,
    Refusal, Runtime, RuntimeResult, ServiceController, StartOptions, reset_consumer_groups,
};
use cohost_control::manifest::{ServiceDef, StartMode, UnitTest};
use std::sync::{Arc, Mutex};

#[derive(Default, Clone)]
struct Knobs {
    advanced: bool,
    runtime_fail: bool,
    reset_fail: bool,
    audit_fail: bool,
    fail_start: Option<&'static str>,
}

#[derive(Clone)]
struct Fake {
    log: Arc<Mutex<Vec<String>>>,
    audits: Arc<Mutex<Vec<LifecycleRecord>>>,
    k: Knobs,
}

impl Fake {
    fn res(&self) -> RuntimeResult {
        if self.k.runtime_fail {
            RuntimeResult::fail("boom")
        } else {
            RuntimeResult::ok()
        }
    }
    fn push(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }
}

impl Runtime for Fake {
    async fn start(&self, id: &str, o: &StartOptions) -> RuntimeResult {
        match &o.env {
            Some(env) => self.push(format!("start {id} {}", json(env))),
            None => self.push(format!("start {id}")),
        }
        if Some(id) == self.k.fail_start {
            RuntimeResult::fail("no image")
        } else {
            self.res()
        }
    }
    async fn stop(&self, id: &str) -> RuntimeResult {
        self.push(format!("stop {id}"));
        self.res()
    }
    async fn restart(&self, id: &str, _o: &StartOptions) -> RuntimeResult {
        self.push(format!("restart {id}"));
        self.res()
    }
}

impl GroupResetter for Fake {
    async fn reset_group(&self, group: &str) -> Result<(), String> {
        if self.k.reset_fail {
            return Err("redis down".into());
        }
        self.push(format!("reset {group}"));
        Ok(())
    }
}

impl Audit for Fake {
    async fn record(&self, rec: &LifecycleRecord) -> Result<(), String> {
        if self.k.audit_fail {
            return Err("bus down".into());
        }
        self.audits.lock().unwrap().push(rec.clone());
        Ok(())
    }
}

/// `{"A":"b","C":"d"}` in the preset's own order, as the TypeScript log wrote it.
fn json(env: &[(String, String)]) -> String {
    let body: Vec<String> = env
        .iter()
        .map(|(k, v)| format!("\"{k}\":\"{v}\""))
        .collect();
    format!("{{{}}}", body.join(","))
}

fn setup(k: Knobs) -> (ServiceController<Fake, Fake, Fake>, Fake) {
    setup_with(k, None)
}

fn setup_with(
    k: Knobs,
    manifest: Option<Vec<ServiceDef>>,
) -> (ServiceController<Fake, Fake, Fake>, Fake) {
    let f = Fake {
        log: Default::default(),
        audits: Default::default(),
        k: k.clone(),
    };
    let c = ServiceController::new(ControllerOptions {
        runtime: f.clone(),
        groups: f.clone(),
        audit: Some(f.clone()),
        by: "test".into(),
        advanced: k.advanced,
        manifest,
    });
    (c, f)
}

fn log(f: &Fake) -> Vec<String> {
    f.log.lock().unwrap().clone()
}

fn fresh() -> ActionOptions {
    ActionOptions {
        mode: Some(StartMode::Fresh),
        isolated: false,
    }
}
fn resume() -> ActionOptions {
    ActionOptions {
        mode: Some(StartMode::Resume),
        isolated: false,
    }
}
fn isolated() -> ActionOptions {
    ActionOptions {
        mode: None,
        isolated: true,
    }
}

// @spec CTRL-GUARD-005
#[tokio::test]
async fn fresh_restart_of_cortex_stops_resets_then_starts() {
    let (c, f) = setup(Knobs::default());
    assert!(c.restart("cortex", ActionOptions::default()).await.ok);
    assert_eq!(log(&f), ["stop cortex", "reset cortex", "start cortex"]);
}

// @spec CTRL-GUARD-005
#[tokio::test]
async fn memory_resumes_by_default_with_a_native_restart() {
    let (c, f) = setup(Knobs::default());
    c.restart("memory", ActionOptions::default()).await;
    assert_eq!(log(&f), ["restart memory"]);
}

// @spec CTRL-GUARD-005
#[tokio::test]
async fn an_explicit_mode_overrides_the_default() {
    let (c, f) = setup(Knobs::default());
    c.restart("memory", fresh()).await;
    assert_eq!(
        log(&f),
        [
            "stop memory",
            "reset memory",
            "reset memory-recall",
            "reset memory-notes",
            "start memory"
        ]
    );
    let (c, f) = setup(Knobs::default());
    c.restart("cortex", resume()).await;
    assert_eq!(log(&f), ["restart cortex"]);
}

// @spec CTRL-GUARD-004, CTRL-GUARD-005
#[tokio::test]
async fn a_fresh_start_resets_then_starts_and_stop_never_resets() {
    let (c, f) = setup(Knobs::default());
    c.start("voice", ActionOptions::default()).await;
    c.stop("voice").await;
    assert_eq!(log(&f), ["reset voice", "start voice", "stop voice"]);
}

// @spec CTRL-GUARD-004
#[tokio::test]
async fn fresh_only_takes_effect_when_the_unit_owns_groups() {
    let (c, f) = setup(Knobs::default());
    c.start("ollama", fresh()).await;
    assert_eq!(log(&f), ["start ollama"]);
}

// @spec CTRL-GUARD-005
#[tokio::test]
async fn a_failed_reset_aborts_the_start_and_is_reported_and_audited() {
    let (c, f) = setup(Knobs {
        reset_fail: true,
        ..Default::default()
    });
    let r = c.restart("cortex", ActionOptions::default()).await;
    assert!(!r.ok);
    assert_eq!(
        r.detail.as_deref(),
        Some("consumer group reset failed: redis down")
    );
    assert_eq!(log(&f), ["stop cortex"]);
    assert!(!f.audits.lock().unwrap()[0].ok);
}

// @spec CTRL-GUARD-006
#[tokio::test]
async fn an_isolated_start_passes_the_preset_and_a_restart_recreates() {
    let (c, f) = setup(Knobs::default());
    c.start(
        "memory",
        ActionOptions {
            mode: None,
            isolated: true,
        },
    )
    .await;
    c.restart(
        "cortex",
        ActionOptions {
            mode: Some(StartMode::Resume),
            isolated: true,
        },
    )
    .await;
    assert_eq!(
        log(&f),
        [
            r#"start memory {"MEMORY_STORE":"memory","MEMORY_EMBEDDER":"hash"}"#,
            "stop cortex",
            r#"start cortex {"LLM_PROVIDER":"mock"}"#
        ]
    );
}

// @spec CTRL-GUARD-006
#[tokio::test]
async fn an_isolated_restart_of_a_unit_with_an_empty_preset_still_stops_then_starts() {
    let (c, f) = setup(Knobs::default());
    c.restart(
        "salience",
        ActionOptions {
            mode: Some(StartMode::Resume),
            isolated: true,
        },
    )
    .await;
    assert_eq!(log(&f), ["stop salience", "start salience {}"]);
}

// @spec CTRL-GUARD-001
#[tokio::test]
async fn an_unknown_id_is_refused_without_running_or_auditing() {
    let (c, f) = setup(Knobs::default());
    for id in ["nope", "cortex; rm -rf /", "dashboard"] {
        let r = c.start(id, ActionOptions::default()).await;
        assert_eq!(r.refused, Some(Refusal::Unknown), "{id}");
        assert!(!r.ok);
        assert_eq!(r.detail.as_deref(), Some("unknown service"));
    }
    assert!(log(&f).is_empty());
    assert!(f.audits.lock().unwrap().is_empty());
}

// @spec CTRL-GUARD-003
#[tokio::test]
async fn infra_is_forbidden_unless_advanced_then_executed_and_never_reset() {
    let (c, f) = setup(Knobs::default());
    assert_eq!(c.stop("redis").await.refused, Some(Refusal::Forbidden));
    let refused = c.start("postgres", ActionOptions::default()).await;
    assert_eq!(refused.refused, Some(Refusal::Forbidden));
    assert!(refused.detail.as_deref().unwrap().contains("--advanced"));
    assert!(
        !refused
            .detail
            .as_deref()
            .unwrap()
            .contains("CONTROL_ADVANCED")
    );
    assert!(log(&f).is_empty());
    let (c, f) = setup(Knobs {
        advanced: true,
        ..Default::default()
    });
    assert!(c.stop("postgres").await.ok);
    assert!(c.restart("redis", fresh()).await.ok);
    assert_eq!(log(&f), ["stop postgres", "restart redis"]);
}

// @spec CTRL-GUARD-007
#[tokio::test]
async fn every_attempt_is_audited_failures_with_their_detail() {
    let (c, f) = setup(Knobs::default());
    c.stop("voice").await;
    assert_eq!(
        *f.audits.lock().unwrap(),
        [LifecycleRecord {
            service: "voice".into(),
            action: LifecycleAction::Stop,
            by: "test".into(),
            ok: true,
            detail: None
        }]
    );
    let (c, f) = setup(Knobs {
        runtime_fail: true,
        ..Default::default()
    });
    c.start("eyes", ActionOptions::default()).await;
    assert_eq!(
        *f.audits.lock().unwrap(),
        [LifecycleRecord {
            service: "eyes".into(),
            action: LifecycleAction::Start,
            by: "test".into(),
            ok: false,
            detail: Some("boom".into())
        }]
    );
}

// @spec CTRL-GUARD-007
#[tokio::test]
async fn an_audit_that_fails_does_not_fail_the_action() {
    let (c, _f) = setup(Knobs {
        audit_fail: true,
        ..Default::default()
    });
    assert!(c.stop("voice").await.ok);
}

// @spec CTRL-GUARD-004
#[tokio::test]
async fn groups_reset_in_order_and_stop_at_the_first_failure() {
    let (_c, f) = setup(Knobs::default());
    assert!(reset_consumer_groups(&f, &["a", "b"]).await.ok);
    assert_eq!(log(&f), ["reset a", "reset b"]);
    let (_c, f) = setup(Knobs {
        reset_fail: true,
        ..Default::default()
    });
    let r = reset_consumer_groups(&f, &["a", "b"]).await;
    assert!(!r.ok);
    assert!(log(&f).is_empty());
}

// @spec CTRL-GUARD-008
#[tokio::test]
async fn an_isolated_start_of_cortex_starts_salience_and_affect_first_each_audited() {
    let (c, f) = setup(Knobs::default());
    assert!(c.start("cortex", isolated()).await.ok);
    assert_eq!(
        log(&f),
        [
            "reset salience",
            "start salience {}",
            "reset affect",
            "start affect {}",
            "reset cortex",
            r#"start cortex {"LLM_PROVIDER":"mock"}"#
        ]
    );
    let audited: Vec<_> = f
        .audits
        .lock()
        .unwrap()
        .iter()
        .map(|a| format!("{} {}", a.action.as_str(), a.service))
        .collect();
    assert_eq!(audited, ["start salience", "start affect", "start cortex"]);
}

// @spec CTRL-GUARD-008
#[tokio::test]
async fn the_closure_is_not_applied_to_other_actions() {
    let (c, f) = setup(Knobs::default());
    c.start("cortex", ActionOptions::default()).await;
    assert_eq!(log(&f), ["reset cortex", "start cortex"]);
    let (c, f) = setup(Knobs::default());
    c.restart("cortex", isolated()).await;
    c.stop("cortex").await;
    assert_eq!(
        log(&f),
        [
            "stop cortex",
            "reset cortex",
            r#"start cortex {"LLM_PROVIDER":"mock"}"#,
            "stop cortex"
        ]
    );
}

fn mk(id: &'static str, requires: &'static [&'static str]) -> ServiceDef {
    ServiceDef {
        id,
        compose_name: id,
        pnpm_filter: None,
        groups: &[],
        default_mode: StartMode::Resume,
        infra: false,
        requires,
        isolated_env: &[],
        config: &[],
        secrets: &[],
        documents: &[],
        state_key: false,
        uses: &[],
        pause: false,
        test: UnitTest {
            inputs: &[],
            observe: &[],
        },
    }
}

// @spec CTRL-GUARD-008
#[tokio::test]
async fn the_closure_is_transitive_deduplicated_and_tolerates_cycles() {
    let manifest = vec![mk("a", &["b", "c"]), mk("b", &["c"]), mk("c", &["a"])];
    let (c, f) = setup_with(Knobs::default(), Some(manifest));
    assert!(c.start("a", isolated()).await.ok);
    assert_eq!(log(&f), ["start c {}", "start b {}", "start a {}"]);
}

// @spec CTRL-GUARD-008
#[tokio::test]
async fn a_required_unit_that_fails_ends_the_start_and_the_named_unit_is_not_started() {
    let (c, f) = setup(Knobs {
        fail_start: Some("affect"),
        ..Default::default()
    });
    let r = c.start("cortex", isolated()).await;
    assert!(!r.ok);
    assert!(r.detail.as_deref().unwrap().contains("affect"));
    assert_eq!(
        log(&f),
        [
            "reset salience",
            "start salience {}",
            "reset affect",
            "start affect {}"
        ]
    );
    let audited: Vec<_> = f
        .audits
        .lock()
        .unwrap()
        .iter()
        .map(|a| format!("{} {}", a.service, a.ok))
        .collect();
    assert_eq!(audited, ["salience true", "affect false"]);
}

// @spec CTRL-GUARD-005
#[tokio::test]
async fn a_failed_stop_during_a_fresh_restart_is_returned_without_a_reset_or_start() {
    let (c, f) = setup(Knobs {
        runtime_fail: true,
        ..Default::default()
    });
    let r = c.restart("cortex", ActionOptions::default()).await;
    assert!(!r.ok);
    assert_eq!(r.detail.as_deref(), Some("boom"));
    assert_eq!(log(&f), ["stop cortex"]);
}

// @spec CTRL-GUARD-007
#[tokio::test]
async fn an_empty_detail_is_no_detail() {
    #[derive(Clone)]
    struct Quiet;
    impl Runtime for Quiet {
        async fn start(&self, _: &str, _: &StartOptions) -> RuntimeResult {
            RuntimeResult {
                ok: false,
                detail: Some(String::new()),
            }
        }
        async fn stop(&self, _: &str) -> RuntimeResult {
            RuntimeResult {
                ok: true,
                detail: Some(String::new()),
            }
        }
        async fn restart(&self, _: &str, _: &StartOptions) -> RuntimeResult {
            RuntimeResult::ok()
        }
    }
    let f = Fake {
        log: Default::default(),
        audits: Default::default(),
        k: Knobs::default(),
    };
    let c = ServiceController::new(ControllerOptions {
        runtime: Quiet,
        groups: f.clone(),
        audit: Some(f.clone()),
        by: "t".into(),
        advanced: false,
        manifest: None,
    });
    assert_eq!(c.stop("voice").await.detail, None);
    let r = c.start("cortex", isolated()).await;
    assert!(!r.ok);
    assert_eq!(
        r.detail.as_deref(),
        Some("required unit salience failed to start")
    );
    assert!(f.audits.lock().unwrap().iter().all(|a| a.detail.is_none()));
}
