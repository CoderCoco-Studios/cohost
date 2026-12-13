//! `GET /stack/log`: the progress record's plain-text log as a file (DASH-HOST-STACK-021, -022, DSRV-STK-024), ported from
//! `services/dashboard/test/stack-log-route.test.ts`. No test runs a program: the stack is a fake `StackOps` whose launch parks.
mod common;
use cohost_control::build_events::BuildEvent;
use cohost_control::controller::{ActionOptions, ControlResult, LifecycleAction, RuntimeResult};
use cohost_control::exec::OutputStream;
use cohost_control::stack::{
    ContainerStatus, DockerState, StackActionKind, StackResult, StackStatus,
};
use cohost_dashboard::access::{SESSION_COOKIE, new_session};
use cohost_dashboard::bus::BoxFut;
use cohost_dashboard::feed::BusReach;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes::{self, App};
use cohost_dashboard::stack::{StackOps, StackRequest, StackService, StackServiceOptions};
use common::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

struct Ops {
    parked: Mutex<Option<oneshot::Sender<StackResult>>>,
    entered: Notify,
}

impl Ops {
    async fn park(&self) -> StackResult {
        let (tx, rx) = oneshot::channel();
        *self.parked.lock().unwrap() = Some(tx);
        self.entered.notify_one();
        rx.await.unwrap_or_default()
    }
}

fn up() -> StackStatus {
    StackStatus {
        docker: DockerState {
            ok: true,
            detail: None,
        },
        services: vec![ContainerStatus {
            service: "cortex".into(),
            status: "running".into(),
            ..Default::default()
        }],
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
        Box::pin(self.park())
    }
    fn rebuild(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park())
    }
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park())
    }
    fn restart_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park())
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

struct Site {
    l: Listeners,
    app: Arc<App>,
    svc: Arc<StackService>,
    ops: Arc<Ops>,
    _dir: tempfile::TempDir,
}

async fn site(with_stack: bool) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path(), Some(TOKEN));
    let mut app = build_app(store, dir.path().join("ui"), dir.path().join("docs"));
    let ops = Arc::new(Ops {
        parked: Default::default(),
        entered: Notify::new(),
    });
    let svc = StackService::new(StackServiceOptions {
        bus: Arc::new(|| BusReach::Connected),
        lock: None,
        pid: Some(1),
        derive: None,
        probe: Duration::from_millis(5000),
        now: Some(Arc::new(|| 1_700_000_000_123)),
    });
    svc.attach(ops.clone());
    svc.probe().await;
    if with_stack {
        app.stack = Some(svc.clone());
    }
    let app = Arc::new(app);
    let l = start_listeners(ListenerOptions {
        router: routes::router(app.clone()),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap();
    Site {
        l,
        app,
        svc,
        ops,
        _dir: dir,
    }
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }
    async fn get(&self, headers: &[(&str, &str)]) -> Resp {
        raw(self.port(), "GET", "/stack/log", headers, b"").await
    }
    async fn authed(&self) -> Resp {
        self.get(&[("Authorization", &format!("Bearer {TOKEN}"))])
            .await
    }
    async fn start(&self, kind: StackActionKind) {
        assert_eq!(self.svc.request(kind).unwrap(), StackRequest::Started(kind));
        self.ops.entered.notified().await;
    }
    fn output(&self, kind: StackActionKind, line: &str) {
        self.svc.build_output(
            kind,
            &BuildEvent::Text {
                stream: OutputStream::Stderr,
                line: line.into(),
            },
        );
    }
}

// @spec DASH-HOST-STACK-021, DSRV-STK-024
#[tokio::test]
async fn it_answers_404_with_no_record_and_the_log_as_an_attachment_while_the_action_runs_and_after_it_ends()
 {
    let s = site(true).await;
    let none = s.authed().await;
    assert_eq!(none.status, 404);
    assert_eq!(
        serde_json::from_str::<Value>(&none.text()).unwrap(),
        json!({"ok": false, "detail": "no build log"})
    );
    s.start(StackActionKind::Rebuild).await;
    s.output(StackActionKind::Rebuild, "step one");
    s.output(StackActionKind::Rebuild, "step two");
    let running = s.authed().await;
    assert_eq!(running.status, 200);
    assert_eq!(
        running.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(running.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        running.header("content-disposition").as_deref(),
        Some("attachment; filename=\"cohost-rebuild-1700000000123.log\"")
    );
    assert_eq!(running.text(), "step one\nstep two\n");
    s.ops
        .parked
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .send(StackResult {
            ok: true,
            ..Default::default()
        })
        .ok();
    let wake = Arc::new(Notify::new());
    let w = wake.clone();
    s.svc.on_change(Arc::new(move |_| w.notify_one()));
    while s.svc.snapshot_now()["action"] != Value::Null {
        tokio::time::timeout(Duration::from_secs(30), wake.notified())
            .await
            .expect("the action never ended");
    }
    let ended = s.authed().await;
    assert_eq!(ended.status, 200);
    let text = ended.text();
    assert!(
        text.starts_with("step one\nstep two\nFINISHED ") && text.ends_with("s\n"),
        "{text:?}"
    );
}

// @spec DSRV-STK-024
#[tokio::test]
async fn a_server_with_no_stack_answers_404_no_build_log() {
    let s = site(false).await;
    let r = s.authed().await;
    assert_eq!(r.status, 404);
    assert_eq!(
        serde_json::from_str::<Value>(&r.text()).unwrap(),
        json!({"ok": false, "detail": "no build log"})
    );
}

// @spec DASH-HOST-STACK-022
#[tokio::test]
async fn only_the_control_token_gate_lets_it_in_and_the_lan_listener_answers_404() {
    let s = site(true).await;
    s.start(StackActionKind::Launch).await;
    let bare = s.get(&[]).await;
    assert_eq!(bare.status, 401);
    assert_eq!(bare.header("www-authenticate").as_deref(), Some("Bearer"));
    assert_eq!(
        s.get(&[("Authorization", "Bearer wrong-token-0123456789abcdef0123")])
            .await
            .status,
        401
    );
    let key = s.app.gate.session_key().await.expect("a session key");
    let cookie = format!("{SESSION_COOKIE}={}", new_session(&key).unwrap());
    assert_eq!(
        s.get(&[("Cookie", &cookie)]).await.status,
        200,
        "a session cookie with no Origin"
    );
    let own = format!("http://127.0.0.1:{}", s.port());
    assert_eq!(
        s.get(&[("Cookie", &cookie), ("Origin", &own)]).await.status,
        200,
        "a same-origin Origin"
    );
    assert_eq!(
        s.get(&[("Cookie", &cookie), ("Origin", "http://evil.example")])
            .await
            .status,
        401,
        "a foreign Origin does not count"
    );
    let lan = raw(
        s.l.lan_addr.port(),
        "GET",
        "/stack/log",
        &[("Authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    assert_eq!(lan.status, 404);
}
