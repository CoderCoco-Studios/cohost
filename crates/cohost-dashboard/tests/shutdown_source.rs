//! A shutdown a caller can end with a named signal, without a real one, and that runs the caller's hook before anything is stopped
//! (DSRV-EMB-009, DSRV-PROC-005): the trigger half, through `Shutdown::manual()`. No test here installs a signal handler or raises a signal; the
//! OS half (`Shutdown::os`, and `os_and_manual`, which differs from it by the trigger alone) is covered by `embedding_signals`.
use cohost_dashboard::embed::Signal;
use cohost_dashboard::start::{Shutdown, ShutdownBounds, shutdown_sequence};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn bounds() -> ShutdownBounds {
    ShutdownBounds {
        hooks: Duration::from_secs(5),
        teardown: Duration::from_secs(5),
        bus: Duration::from_secs(5),
    }
}

/// Runs the sequence over `shutdown` and answers the signal and the order in which the hook and the three phases ran.
async fn run(shutdown: Shutdown, order: Arc<Mutex<Vec<&'static str>>>) -> Option<Signal> {
    let mark = |name: &'static str| {
        let order = order.clone();
        async move { order.lock().unwrap().push(name) }
    };
    shutdown_sequence(
        &mut Some(shutdown),
        bounds(),
        Box::pin(mark("hooks")),
        Box::pin(mark("teardown")),
        Box::pin(mark("bus")),
    )
    .await
}

// @spec DSRV-EMB-009
#[tokio::test]
async fn a_trigger_names_the_signal_that_ended_the_run() {
    for signal in [Signal::Interrupt, Signal::Terminate] {
        let (shutdown, trigger) = Shutdown::manual();
        trigger.fire_signal(signal);
        let order = Arc::default();
        assert_eq!(run(shutdown, order).await, Some(signal));
    }
}

// @spec DSRV-EMB-009
#[tokio::test]
async fn a_trigger_fired_without_a_signal_names_none_and_the_next_run_does_not_inherit_a_signal() {
    let (shutdown, trigger) = Shutdown::manual();
    trigger.fire();
    assert_eq!(run(shutdown, Arc::default()).await, None);
    let (shutdown, trigger) = Shutdown::manual();
    trigger.fire_signal(Signal::Terminate);
    assert_eq!(run(shutdown, Arc::default()).await, Some(Signal::Terminate));
}

// @spec DSRV-PROC-005
#[tokio::test]
async fn the_hook_runs_once_after_the_shutdown_is_asked_for_and_before_the_first_phase() {
    let (shutdown, trigger) = Shutdown::manual();
    let order: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let hook = {
        let order = order.clone();
        Arc::new(move || order.lock().unwrap().push("before"))
    };
    let shutdown = shutdown.before_stop(hook);
    // Nothing has asked yet: the hook has not run.
    let sequence = tokio::spawn(run(shutdown, order.clone()));
    tokio::task::yield_now().await;
    assert!(order.lock().unwrap().is_empty());
    trigger.fire_signal(Signal::Interrupt);
    assert_eq!(sequence.await.unwrap(), Some(Signal::Interrupt));
    assert_eq!(
        *order.lock().unwrap(),
        vec!["before", "hooks", "teardown", "bus"]
    );
}
