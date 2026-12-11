//! The start of the app, end to end through `run` with a fake window, a fake opener, captured standard streams and a real dashboard server in
//! process on named temporary locations (DESK-PROC-001 to -004, -007, -009, -014 to -019, -021). No test raises a real signal.
mod common;
use cohost_desktop::args::USAGE;
use common::fake_window::{Op, next_op};
use common::rig::Rig;
use common::{Reply, fake_at, http, listing, occupy, raw};
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn quick_probe(s: &mut common::rig::Setup) {
    s.probe_limit = Duration::from_millis(300);
}

// @spec DESK-PROC-001
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_argument_writes_the_usage_and_exits_2_before_the_store_is_opened_or_a_listener_is_bound()
 {
    let bad: &[&[&str]] = &[
        &["--bogus"],
        &["positional"],
        &["--host"],
        &["--host", "not an address!"],
        &["--advanced", "--advanced"],
        &["--host", "127.0.0.1", "--host", "127.0.0.1"],
        &["--open"],
    ];
    for args in bad {
        let mut rig = Rig::new(false);
        let before = listing(rig.dir.path());
        rig.start(args);
        assert_eq!(rig.finish().await, 2, "{args:?}");
        let err = rig.stderr.text();
        assert!(err.contains(USAGE), "{args:?}: {err}");
        assert!(
            err.contains("--host") && err.contains("--advanced"),
            "{err}"
        );
        assert_eq!(rig.stdout.text(), "", "{args:?}");
        assert!(rig.window.ops().is_empty(), "no window is made: {args:?}");
        assert_eq!(
            listing(rig.dir.path()),
            before,
            "nothing was written: {args:?}"
        );
        // No listener was bound: both ports are still free.
        drop(occupy(rig.port));
        drop(occupy(rig.lan_port));
    }
}

// @spec DESK-PROC-001
#[tokio::test(flavor = "multi_thread")]
async fn both_options_in_either_order_start_the_app() {
    let mut rig = Rig::new(false);
    rig.start(&["--advanced", "--host", "127.0.0.1"]);
    let shown = rig.shown().await;
    assert!(
        shown.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{shown}"
    );
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-PROC-003, DESK-PROC-007, DESK-PROC-017, DESK-PROC-019
#[tokio::test(flavor = "multi_thread")]
async fn a_second_launch_raises_the_running_app_exits_0_and_starts_no_server_and_no_window() {
    let mut first = Rig::new(false);
    first.start(&[]);
    first.shown().await;
    let given = first.given.clone();
    let mut second = Rig::with(false, |s| s.given = Some(given));
    second.start(&[]);
    assert_eq!(second.finish().await, 0);
    assert!(
        second.window.ops().is_empty(),
        "the second launch made no window"
    );
    assert_eq!(second.stderr.text(), "");
    assert_eq!(second.stdout.text(), "");
    next_op(&mut first.ops, |o| *o == Op::Raise).await;
    assert_eq!(first.close_and_finish().await, 0);
}

// @spec DESK-PROC-009
#[tokio::test(flavor = "multi_thread")]
async fn the_second_launch_probes_the_address_of_its_own_host_argument() {
    let mut first = Rig::new(false);
    first.start(&["--host", "127.0.0.2"]);
    first.shown().await;
    let given = first.given.clone();
    let mut second = Rig::with(false, |s| s.given = Some(given));
    second.start(&["--host", "127.0.0.2"]);
    assert_eq!(second.finish().await, 0);
    next_op(&mut first.ops, |o| *o == Op::Raise).await;
    assert_eq!(first.close_and_finish().await, 0);
}

// @spec DESK-PROC-009, DESK-PROC-019
#[tokio::test(flavor = "multi_thread")]
async fn the_store_is_opened_for_writing_only_after_the_probe_has_found_no_running_instance() {
    // Something answers as the app on the port the store names, and the app has written no nonce: the second launch fails to raise it, and
    // by then it has written nothing under the site, not the store, not a side file, not a directory.
    let mut rig = Rig::new(false);
    let before = listing(rig.dir.path());
    let dirs_before = std::fs::read_dir(&rig.data).unwrap().count();
    let _app = fake_at(
        rig.port,
        Reply::AppThen(http("403 Forbidden", &[], "forbidden")),
    )
    .await;
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    assert!(
        rig.stderr.text().contains("raise nonce file"),
        "{}",
        rig.stderr.text()
    );
    assert_eq!(listing(rig.dir.path()), before);
    assert_eq!(std::fs::read_dir(&rig.data).unwrap().count(), dirs_before);
    assert!(rig.window.ops().is_empty());
}

// @spec DESK-PROC-016, DESK-PROC-017
#[tokio::test(flavor = "multi_thread")]
async fn a_second_launch_that_reads_another_nonce_exits_1_names_the_cause_not_the_nonce_and_the_first_keeps_running()
 {
    let mut first = Rig::new(false);
    first.start(&[]);
    first.shown().await;
    std::fs::write(first.nonce_file(), "another-nonce").unwrap();
    let given = first.given.clone();
    let mut second = Rig::with(false, |s| s.given = Some(given));
    second.start(&[]);
    assert_eq!(second.finish().await, 1);
    let err = second.stderr.text();
    assert!(err.contains("403"), "{err}");
    assert!(!second.everything().contains("another-nonce"));
    assert!(second.window.ops().is_empty());
    assert!(!first.window.ops().contains(&Op::Raise));
    assert_eq!(first.close_and_finish().await, 0);
    // The file holds another nonce, so the stopping app left it (DESK-PROC-016).
    assert_eq!(
        std::fs::read_to_string(first.nonce_file()).unwrap(),
        "another-nonce"
    );
}

// @spec DESK-PROC-004
#[tokio::test(flavor = "multi_thread")]
async fn a_listener_that_cannot_bind_names_every_failed_port_and_cause_opens_no_window_and_exits_1()
{
    let mut rig = Rig::with(false, quick_probe);
    let (_a, _b) = (occupy(rig.port), occupy(rig.lan_port));
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    let err = rig.stderr.text();
    for port in [rig.port, rig.lan_port] {
        assert!(
            err.lines()
                .any(|l| l.starts_with(&format!("port {port}: "))),
            "{port}: {err}"
        );
    }
    assert!(rig.window.ops().is_empty(), "no window");
    assert_eq!(rig.stdout.text(), "", "no headless unlock line");
    assert!(!err.contains("Unlock"), "{err}");
}

// @spec DESK-PROC-004
#[tokio::test(flavor = "multi_thread")]
async fn one_listener_that_cannot_bind_is_the_only_one_named_and_the_other_is_released() {
    let mut rig = Rig::with(false, quick_probe);
    let held = occupy(rig.lan_port);
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    let err = rig.stderr.text();
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.starts_with(&format!("port {}: ", rig.lan_port)),
        "{err}"
    );
    drop(held);
    drop(occupy(rig.port));
}

// @spec DESK-PROC-004
#[tokio::test(flavor = "multi_thread")]
async fn config_recovery_modes_listener_that_cannot_bind_is_reported_the_same_way() {
    let mut rig = Rig::with(true, quick_probe);
    let _held = occupy(rig.port);
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    let err = rig.stderr.text();
    assert!(err.starts_with(&format!("port {}: ", rig.port)), "{err}");
    assert!(rig.window.ops().is_empty());
}

// @spec DESK-PROC-004
#[tokio::test(flavor = "multi_thread")]
async fn a_bind_failure_counts_only_when_no_app_answered() {
    // The first app holds the port: a second launch raises it, whatever a bind would have said.
    let mut first = Rig::new(false);
    first.start(&[]);
    first.shown().await;
    let given = first.given.clone();
    let mut second = Rig::with(false, |s| s.given = Some(given));
    second.start(&[]);
    assert_eq!(second.finish().await, 0);
    assert_eq!(second.stderr.text(), "");
    assert_eq!(first.close_and_finish().await, 0);
}

// @spec DESK-PROC-018
#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_fails_for_another_reason_opens_no_window_writes_nothing_of_its_own_and_exits_1()
 {
    let mut rig = Rig::with(false, |s| {
        s.env.insert("CONTROL_TOKEN".into(), "x".into());
    });
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    assert_eq!(rig.stderr.text(), "");
    assert_eq!(rig.stdout.text(), "");
    assert!(rig.window.ops().is_empty());
    assert!(
        !rig.nonce_file().exists(),
        "the nonce file of a start that failed is deleted"
    );
}

// @spec DESK-PROC-014, DESK-PROC-016, DESK-PROC-019
#[tokio::test(flavor = "multi_thread")]
async fn the_nonce_is_written_privately_before_the_window_shows_and_is_in_no_stream_or_log_and_is_deleted_on_stop()
 {
    let mut rig = Rig::new(false);
    rig.start(&[]);
    rig.shown().await;
    let file = rig.nonce_file();
    let nonce = std::fs::read_to_string(&file).unwrap();
    assert_eq!(nonce.len(), 43, "32 bytes in base64url");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(file.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(!rig.everything().contains(&nonce));
    assert_eq!(rig.close_and_finish().await, 0);
    assert!(!file.exists());
}

// @spec DESK-PROC-014
#[tokio::test(flavor = "multi_thread")]
async fn a_nonce_left_by_a_crashed_run_is_replaced() {
    let mut rig = Rig::new(false);
    std::fs::create_dir_all(rig.nonce_file().parent().unwrap()).unwrap();
    std::fs::write(rig.nonce_file(), "stale").unwrap();
    rig.start(&[]);
    rig.shown().await;
    assert_ne!(std::fs::read_to_string(rig.nonce_file()).unwrap(), "stale");
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-PROC-015
#[tokio::test(flavor = "multi_thread")]
async fn a_nonce_file_that_cannot_be_written_warns_once_to_both_holds_no_nonce_and_the_server_runs()
{
    let mut rig = Rig::new(false);
    // `app` is a file, so the directory cannot be made.
    std::fs::write(rig.nonce_file().parent().unwrap(), "in the way").unwrap();
    rig.start(&[]);
    rig.shown().await;
    let err = rig.stderr.text();
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("raise-nonce"), "{err}");
    assert_eq!(rig.log_lines().len(), 1, "{:?}", rig.log_lines());
    assert!(rig.log_lines()[0].contains("raise-nonce"));
    // The server runs, and every raise is refused, whatever it carries.
    let r = raw(
        rig.port,
        "POST",
        "/app/raise",
        &[("x-cohost-raise", "anything")],
    )
    .await;
    assert_eq!(r.status, 403);
    assert!(!rig.window.ops().contains(&Op::Raise));
    assert_eq!(raw(rig.port, "GET", "/health", &[]).await.status, 200);
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-PROC-021
#[tokio::test(flavor = "multi_thread")]
async fn no_named_data_directory_warns_once_to_both_and_holds_no_nonce() {
    // The unnamed data directory makes the stored port unreadable, so the probe goes to the port `Deps` carries (an OS-assigned free
    // one here). The start itself is refused in a test run that names no data directory, so the "server starts as otherwise" half of
    // the line is shown by the unwritable-file test above, which takes the same path (a warning, no nonce, a running server); this test
    // shows the warning and the absence of a nonce for the unnamed directory.
    let rig = Rig::new(false);
    let mut given = rig.given.clone();
    given.data_dir = None;
    let mut rig = Rig::with(false, |s| s.given = Some(given));
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    let err = rig.stderr.text();
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("no raise nonce file was written"), "{err}");
    assert_eq!(rig.log_lines().len(), 1);
    assert!(!rig.data.join("app").exists());
}

// @spec DESK-PROC-014
#[tokio::test(flavor = "multi_thread")]
async fn the_nonce_file_exists_before_the_server_starts_to_bind_even_when_the_bind_fails() {
    // The stack factory is called by the start right before it binds its listeners. Both ports are held, so the start fails: the file the
    // factory saw is the proof that the nonce was made before the bind, and the failed start deletes it.
    #[derive(Clone)]
    struct NoDocker;
    impl cohost_control::exec::Exec for NoDocker {
        fn exec(
            &self,
            _: &str,
            _: &[String],
            _: &cohost_control::exec::ExecOptions,
        ) -> impl std::future::Future<
            Output = Result<cohost_control::exec::ExecOutput, cohost_control::exec::ExecError>,
        > + Send {
            std::future::ready(Err(cohost_control::exec::ExecError::new(
                "no program runs in a test",
            )))
        }
    }
    let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
    let mut rig = Rig::with(false, |s| {
        s.probe_limit = Duration::from_millis(300);
    });
    let (file, record) = (rig.nonce_file(), seen.clone());
    let factory: cohost_dashboard::start::StackFactory = Arc::new(move || {
        record.lock().unwrap().push(file.exists());
        cohost_dashboard::stack::StackConfig::with_exec(NoDocker)
    });
    rig.set_stack(factory);
    let (_a, _b) = (occupy(rig.port), occupy(rig.lan_port));
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty(), "the start called the stack factory");
    assert!(seen.iter().all(|exists| *exists), "{seen:?}");
    assert!(!rig.nonce_file().exists());
}
