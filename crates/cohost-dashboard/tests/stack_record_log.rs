//! The log line of each plain line a record's build terminal yields (DASH-HOST-STACK-012). Alone in its test binary: a `tracing` callsite
//! that another test of the same process reached first, under no subscriber, would not be enabled for this test's own.
mod common;
use cohost_control::build_events::BuildEvent;
use cohost_control::controller::{ActionOptions, ControlResult, LifecycleAction, RuntimeResult};
use cohost_control::exec::OutputStream;
use cohost_control::stack::{DockerState, StackActionKind, StackResult, StackStatus};
use cohost_dashboard::bus::BoxFut;
use cohost_dashboard::feed::BusReach;
use cohost_dashboard::stack::{StackOps, StackRequest, StackService, StackServiceOptions};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

struct Ops {
    parked: Mutex<Option<oneshot::Sender<StackResult>>>,
    entered: Notify,
}

fn up() -> StackStatus {
    StackStatus {
        docker: DockerState {
            ok: true,
            detail: None,
        },
        services: vec![],
    }
}

impl StackOps for Ops {
    fn status(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(async { up() })
    }
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(async { up() })
    }
    fn launch(&self) -> BoxFut<'_, StackResult> {
        Box::pin(async {
            let (tx, rx) = oneshot::channel();
            *self.parked.lock().unwrap() = Some(tx);
            self.entered.notify_one();
            rx.await.unwrap_or_default()
        })
    }
    fn rebuild(&self) -> BoxFut<'_, StackResult> {
        self.launch()
    }
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        self.launch()
    }
    fn restart_all(&self) -> BoxFut<'_, StackResult> {
        self.launch()
    }
    fn consolidate(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async {
            RuntimeResult {
                ok: true,
                detail: None,
            }
        })
    }
    fn reembed(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async { RuntimeResult::ok() })
    }
    fn reflect(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async { RuntimeResult::ok() })
    }
    fn lifecycle(
        &self,
        _: LifecycleAction,
        _: &str,
        _: ActionOptions,
    ) -> BoxFut<'_, ControlResult> {
        Box::pin(async {
            ControlResult {
                ok: true,
                detail: None,
                refused: None,
            }
        })
    }
}

// @spec DASH-HOST-STACK-012
#[tokio::test]
async fn each_plain_line_is_logged_at_info_as_kind_bar_line_finished_included_and_no_event_in_its_json_form()
 {
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(dir.path());
    let svc = StackService::new(StackServiceOptions {
        bus: Arc::new(|| BusReach::Connected),
        lock: None,
        pid: Some(1),
        derive: None,
        probe: Duration::from_millis(5000),
        now: Some(Arc::new(|| 1_000)),
    });
    let ops = Arc::new(Ops {
        parked: Default::default(),
        entered: Notify::new(),
    });
    svc.attach(ops.clone());
    svc.probe().await;
    let requested =
        tracing::dispatcher::with_default(&dispatch, || svc.request(StackActionKind::Launch));
    assert_eq!(
        requested.unwrap(),
        StackRequest::Started(StackActionKind::Launch)
    );
    ops.entered.notified().await;
    let event = BuildEvent::Text {
        stream: OutputStream::Stderr,
        line: "hello".into(),
    };
    tracing::dispatcher::with_default(&dispatch, || {
        svc.build_output(StackActionKind::Launch, &event)
    });
    let wake = Arc::new(Notify::new());
    let w = wake.clone();
    svc.on_change(Arc::new(move |_| w.notify_one()));
    ops.parked
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .send(StackResult {
            ok: true,
            ..Default::default()
        })
        .ok();
    while !svc.snapshot_now()["action"].is_null() {
        tokio::time::timeout(Duration::from_secs(30), wake.notified())
            .await
            .expect("the action never ended");
    }
    let entries = out.entries();
    let lines: Vec<&serde_json::Value> = entries
        .iter()
        .filter(|e| {
            e["msg"]
                .as_str()
                .is_some_and(|m| m.starts_with("launch | "))
        })
        .collect();
    assert_eq!(lines.len(), 2, "{}", out.text());
    assert_eq!(lines[0]["msg"], "launch | hello");
    assert!(
        lines[1]["msg"]
            .as_str()
            .unwrap()
            .starts_with("launch | FINISHED ")
    );
    assert!(lines.iter().all(|e| e["level"] == 30), "at info");
    assert!(
        !out.text().contains("\"vertexes\"") && !out.text().contains("\"type\":\"text\""),
        "no build event in its JSON form"
    );
}
