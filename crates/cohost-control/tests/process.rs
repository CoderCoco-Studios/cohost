//! The process exec, streamed (CTRL-STACK-021) and buffered (CTRL-STACK-055 to -057), against real programs. Ported from the streaming-exec cases of `build-progress.test.ts`.
use cohost_control::exec::{Exec, ExecOptions, OutputStream, ProcessExec};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn sh(script: &str) -> Vec<String> {
    vec!["-c".into(), script.into()]
}

fn opts() -> ExecOptions {
    ExecOptions {
        env: BTreeMap::from([(
            "PATH".to_string(),
            std::env::var("PATH").unwrap_or_default(),
        )]),
        cwd: std::env::temp_dir(),
        ..Default::default()
    }
}

type Chunks = Arc<Mutex<Vec<(String, OutputStream)>>>;

fn recording(mut o: ExecOptions) -> (ExecOptions, Chunks) {
    let chunks: Chunks = Default::default();
    let c = chunks.clone();
    o.on_output = Some(Arc::new(move |s, st| {
        c.lock().unwrap().push((s.to_string(), st))
    }));
    (o, chunks)
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn with_on_output_both_streams_are_forwarded_and_only_a_64_kib_tail_of_each_is_kept() {
    let (o, chunks) = recording(opts());
    let script = "head -c 100000 /dev/zero | tr '\\0' o; printf END-OUT; head -c 100000 /dev/zero | tr '\\0' e >&2; printf END-ERR >&2";
    let r = ProcessExec::default()
        .exec("sh", &sh(script), &o)
        .await
        .unwrap();
    let all: String = chunks
        .lock()
        .unwrap()
        .iter()
        .map(|(c, _)| c.as_str())
        .collect();
    assert!(all.contains("END-OUT") && all.contains("END-ERR"));
    assert_eq!(all.len(), 200_014);
    assert_eq!(r.stdout.len(), 65_536);
    assert!(r.stdout.ends_with("END-OUT"));
    assert_eq!(r.stderr.len(), 65_536);
    assert!(r.stderr.ends_with("END-ERR"));
    assert!(
        chunks
            .lock()
            .unwrap()
            .iter()
            .any(|(_, s)| *s == OutputStream::Stderr)
    );
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_failed_streamed_command_carries_the_tail_of_its_output_and_its_status() {
    let (o, _) = recording(opts());
    let e = ProcessExec::default()
        .exec(
            "sh",
            &sh("head -c 70000 /dev/zero | tr '\\0' x >&2; printf LAST >&2; exit 3"),
            &o,
        )
        .await
        .unwrap_err();
    assert_eq!(e.stderr.len(), 65_536);
    assert!(e.stderr.ends_with("LAST"));
    assert_eq!(e.code, Some(3));
    assert!(!e.killed);
    assert!(e.message.contains("exit 3"), "{}", e.message);
}

/// A shell script that starts a grandchild holding stdout and stderr open for 15 seconds, prints `started`, then runs `tail`.
fn holder(tail: &str) -> Vec<String> {
    sh(&format!("sleep 15 & echo started; {tail}"))
}
const BOUND: Duration = Duration::from_secs(10);

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_program_that_ignores_sigterm_gets_sigkill_after_the_grace_and_settles_while_a_grandchild_holds_the_pipes()
 {
    let (mut o, chunks) = recording(opts());
    o.timeout_ms = Some(300);
    let t0 = Instant::now();
    let e = ProcessExec::new(300, 200)
        .exec("sh", &holder("trap '' TERM; while :; do sleep 1; done"), &o)
        .await
        .unwrap_err();
    assert!(e.killed);
    assert_eq!(e.signal.as_deref(), Some("SIGKILL"));
    assert!(t0.elapsed() < BOUND, "settled after {:?}", t0.elapsed());
    assert_eq!(
        chunks.lock().unwrap()[0],
        ("started\n".to_string(), OutputStream::Stdout)
    );
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_program_that_exits_on_sigterm_settles_at_the_timeout_without_waiting_for_the_kill_grace_or_a_grandchild()
 {
    let (mut o, _) = recording(opts());
    o.timeout_ms = Some(300);
    let t0 = Instant::now();
    let e = ProcessExec::new(60_000, 200)
        .exec("sh", &holder("while :; do sleep 1; done"), &o)
        .await
        .unwrap_err();
    assert!(e.killed);
    assert_eq!(e.signal.as_deref(), Some("SIGTERM"));
    assert!(t0.elapsed() < BOUND, "settled after {:?}", t0.elapsed());
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_program_that_exits_zero_on_its_own_resolves_while_a_grandchild_holds_the_pipes() {
    let (mut o, _) = recording(opts());
    o.timeout_ms = Some(60_000);
    let t0 = Instant::now();
    let r = ProcessExec::new(60_000, 200)
        .exec("sh", &holder("sleep 0.1; exit 0"), &o)
        .await
        .unwrap();
    assert!(t0.elapsed() < BOUND, "settled after {:?}", t0.elapsed());
    assert!(r.stdout.contains("started"));
}

// @spec CTRL-STACK-055
#[tokio::test]
async fn without_on_output_a_command_is_buffered_and_a_timeout_kills_it() {
    let r = ProcessExec::default()
        .exec("sh", &sh("printf out; printf err >&2"), &opts())
        .await
        .unwrap();
    assert_eq!((r.stdout.as_str(), r.stderr.as_str()), ("out", "err"));
    let mut o = opts();
    o.timeout_ms = Some(200);
    let t0 = Instant::now();
    let e = ProcessExec::default()
        .exec("sleep", &["5".to_string()], &o)
        .await
        .unwrap_err();
    assert!(e.killed && t0.elapsed() < Duration::from_secs(4));
    let bad = ProcessExec::default()
        .exec("sh", &sh("echo boom >&2; exit 2"), &opts())
        .await
        .unwrap_err();
    assert_eq!((bad.code, bad.stderr.trim()), (Some(2), "boom"));
}

// @spec STORE-DLV-001
#[tokio::test]
async fn the_input_goes_to_standard_input_and_the_environment_is_not_inherited() {
    let mut o = opts();
    o.input = Some("hello credentials".into());
    let r = ProcessExec::default().exec("cat", &[], &o).await.unwrap();
    assert_eq!(r.stdout, "hello credentials");
    let mut o = opts();
    o.env.insert("ONLY".into(), "1".into());
    unsafe { std::env::set_var("COHOST_TEST_AMBIENT", "leak") };
    let r = ProcessExec::default()
        .exec("sh", &sh("echo \"${COHOST_TEST_AMBIENT-unset}|$ONLY\""), &o)
        .await
        .unwrap();
    assert_eq!(r.stdout.trim(), "unset|1");
}

// @spec CTRL-STACK-055
#[tokio::test]
async fn a_program_that_cannot_start_is_an_error_naming_it() {
    let e = ProcessExec::default()
        .exec("cohost-no-such-program", &[], &opts())
        .await
        .unwrap_err();
    assert!(
        e.message.contains("cohost-no-such-program"),
        "{}",
        e.message
    );
    assert_eq!(e.code, None);
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_multibyte_character_split_across_two_reads_is_forwarded_whole() {
    let (o, chunks) = recording(opts());
    let r = ProcessExec::default()
        .exec("sh", &sh("printf '\\303'; sleep 0.3; printf '\\251'"), &o)
        .await
        .unwrap();
    let all: String = chunks
        .lock()
        .unwrap()
        .iter()
        .map(|(c, _)| c.as_str())
        .collect();
    assert_eq!(all, "é");
    assert_eq!(r.stdout, "é");
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_panicking_output_callback_does_not_fail_the_command() {
    let mut o = opts();
    o.on_output = Some(Arc::new(|_, _| {
        panic!("a progress callback must not fail the command")
    }));
    let r = ProcessExec::default()
        .exec("sh", &sh("echo hi"), &o)
        .await
        .unwrap();
    assert_eq!(r.stdout.trim(), "hi");
}

// @spec CTRL-STACK-056
#[tokio::test]
async fn a_buffered_command_that_prints_without_end_is_stopped_at_the_buffer_cap() {
    let t0 = Instant::now();
    let e = ProcessExec::new(300, 200)
        .exec("yes", &[], &opts())
        .await
        .unwrap_err();
    assert!(e.message.contains("maxBuffer exceeded"), "{}", e.message);
    assert!(e.killed);
    assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
    assert!(
        e.stdout.len() <= 16 * 1024 * 1024,
        "the output kept is capped: {}",
        e.stdout.len()
    );
}

// @spec CTRL-STACK-057
#[tokio::test]
async fn a_program_that_exits_at_its_timeout_is_not_reported_as_timed_out() {
    // The program exits 0 at about the moment the timeout fires; whichever the runtime sees first, an exit that happened is an exit.
    for _ in 0..20 {
        let mut o = opts();
        o.timeout_ms = Some(100);
        let r = ProcessExec::default()
            .exec("sh", &sh("sleep 0.1; exit 0"), &o)
            .await;
        if let Err(e) = r {
            assert!(
                !e.killed || e.signal.is_some(),
                "a clean exit became a timeout: {e:?}"
            );
        }
    }
}

// @spec CTRL-STACK-057
#[tokio::test]
async fn a_buffered_command_that_exits_0_on_its_timeout_signal_has_succeeded() {
    // As Node's `execFile` does: status 0 and no signal is a success, whenever the timeout signal was sent.
    let mut o = opts();
    o.timeout_ms = Some(200);
    let r = ProcessExec::default()
        .exec(
            "sh",
            &sh("trap 'echo done; exit 0' TERM; sleep 5 >/dev/null 2>&1 & wait"),
            &o,
        )
        .await
        .unwrap();
    assert_eq!(r.stdout.trim(), "done");
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_streamed_command_that_exits_0_on_its_timeout_signal_has_timed_out() {
    let mut o = opts();
    o.timeout_ms = Some(200);
    let (o, _chunks) = recording(o);
    let e = ProcessExec::default()
        .exec(
            "sh",
            &sh("trap 'exit 0' TERM; sleep 5 >/dev/null 2>&1 & wait"),
            &o,
        )
        .await
        .unwrap_err();
    assert!(e.message.contains("timed out"), "{}", e.message);
    assert!(e.killed);
    assert_eq!(e.code, Some(0));
    assert_eq!(e.signal, None);
}

// @spec CTRL-STACK-055
#[tokio::test]
async fn a_signal_is_named_as_node_names_it() {
    let e = ProcessExec::default()
        .exec("sh", &sh("kill -USR1 $$"), &opts())
        .await
        .unwrap_err();
    assert_eq!(e.signal.as_deref(), Some("SIGUSR1"));
    let e = ProcessExec::default()
        .exec("sh", &sh("kill -SEGV $$"), &opts())
        .await
        .unwrap_err();
    assert_eq!(e.signal.as_deref(), Some("SIGSEGV"));
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn invalid_utf8_is_replaced_without_slowing_the_reader() {
    let (o, chunks) = recording(opts());
    let t0 = Instant::now();
    ProcessExec::default()
        .exec("sh", &sh("head -c 65536 /dev/zero | tr '\\0' '\\377'"), &o)
        .await
        .unwrap();
    let all: String = chunks
        .lock()
        .unwrap()
        .iter()
        .map(|(c, _)| c.as_str())
        .collect();
    assert_eq!(all.chars().count(), 65_536);
    assert!(all.chars().all(|c| c == '\u{FFFD}'));
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
}

// @spec CTRL-STACK-021
#[tokio::test]
async fn a_cancelled_exec_stops_forwarding_output() {
    let (o, chunks) = recording(opts());
    let args = sh("sleep 15 & while :; do echo tick; sleep 0.05; done");
    let exec = ProcessExec::default();
    let fut = exec.exec("sh", &args, &o);
    assert!(
        tokio::time::timeout(Duration::from_millis(300), fut)
            .await
            .is_err(),
        "the command was still running"
    );
    let seen = chunks.lock().unwrap().len();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        chunks.lock().unwrap().len(),
        seen,
        "no reader outlives the cancelled exec"
    );
}
