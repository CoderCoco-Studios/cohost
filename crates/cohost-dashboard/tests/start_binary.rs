//! The binary's start path over a real process (DSRV-LOC-001, -002, -004, DSRV-PROC-002, DSRV-START-010, -011): the locations come
//! from `COHOST_TEST_ROOT` alone, every one under a fresh temporary directory; `PATH` is one temporary directory holding an inert
//! `docker`, so the stack the binary names can reach nothing real; the store, the key and the token are fake. A signal goes only to the
//! child a test spawned, by its process id, and every child is killed and reaped on every path.
mod common;
mod recovery_site;
use cohost_store::store::{Notice, Profile, Store, StoreOptions};
use recovery_site::raw_section;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const TOKEN: &str = "test-control-token-0123456789abcdef-0123";

struct Run {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Run {
    /// A stdout line that satisfies `want`, within 30 s.
    fn line(&mut self, want: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(l) => {
                    self.seen.push(l.clone());
                    if want(&l) {
                        return l;
                    }
                }
                Err(_) => panic!("no such line within 30 s; seen: {:#?}", self.seen),
            }
        }
    }

    /// Sends SIGTERM to the child itself, by its pid, and waits at most 20 s for its exit status.
    fn terminate_and_wait(&mut self) -> Option<i32> {
        // SAFETY: the pid is a child this test spawned and has not reaped.
        let sent = unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) };
        assert_eq!(sent, 0);
        self.wait(20)
    }

    fn wait(&mut self, secs: u64) -> Option<i32> {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                return s.code();
            }
            assert!(
                Instant::now() < end,
                "the child did not exit; seen: {:#?}",
                self.seen
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct World {
    base: tempfile::TempDir,
    root: PathBuf,
    port: u16,
}

/// A workspace root in a fresh temporary directory with a seeded store, a token and free ports, and a `bin` holding an inert `docker`.
fn world(invalid: bool) -> World {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("ws");
    let keys = root.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let mut o = StoreOptions::new(&root.join("data"));
    o.key_file = Some(keys.join("master.key"));
    o.profile = Profile::Dashboard;
    o.seed_dir = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config"));
    o.notice = Some(Notice {
        is_tty: false,
        write: Box::new(|_| {}),
        warn: Box::new(|_| {}),
    });
    o.warn = Some(Box::new(|_| {}));
    let mut s = Store::open(&o).unwrap();
    s.set_token(TOKEN).unwrap();
    let port = free_port();
    for (k, v) in [
        ("dashboard.port", port),
        ("dashboard.lan_port", free_port()),
    ] {
        s.set_key(k, &json!(v), &Default::default()).unwrap();
    }
    drop(s);
    if invalid {
        raw_section(
            &root.join("data"),
            "llm",
            &json!({"temperature": 99, "retired_key": true}),
        );
    }
    let bin = base.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let docker = bin.join("docker");
    std::fs::write(&docker, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&docker, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    World { base, root, port }
}

/// The binary with an environment built here, holding nothing of the caller's.
fn command(w: &World, root: &str, path: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cohost-dashboard"));
    c.env_clear()
        .env("PATH", path)
        .env("HOME", w.base.path())
        .env("TMPDIR", w.base.path())
        .env("COHOST_TEST_ENV", "1")
        .env("COHOST_TEST_ROOT", root)
        .env("REDIS_URL", "redis://127.0.0.1:1")
        .current_dir(w.base.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn spawn(mut c: Command) -> Run {
    let mut child = c.spawn().unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, lines) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    Run {
        child,
        lines,
        seen: Vec::new(),
    }
}

fn bin_path(w: &World) -> String {
    w.base.path().join("bin").to_string_lossy().into_owned()
}

// @spec DSRV-LOC-001, DSRV-LOC-004
#[test]
fn a_test_run_with_no_root_named_ends_with_status_1_and_a_fatal_line_before_anything_is_touched() {
    let w = world(false);
    let empty = w.base.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let mut c = command(&w, "", &bin_path(&w));
    c.env_remove("COHOST_TEST_ROOT").current_dir(&empty);
    let mut run = spawn(c);
    let line = run.line(|l| l.contains("the dashboard cannot start"));
    assert!(line.contains("workspace root"), "{line}");
    assert_eq!(run.wait(20), Some(1));
    assert_eq!(
        std::fs::read_dir(&empty).unwrap().count(),
        0,
        "nothing was created"
    );
    let before: Vec<_> = std::fs::read_dir(w.root.join("data"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(!before.iter().any(|n| n == "control.lock"));
    let mut err = String::new();
    std::io::Read::read_to_string(run.child.stderr.as_mut().unwrap(), &mut err).unwrap();
    assert_eq!(err, "", "nothing on standard error");
}

// @spec DSRV-LOC-002
#[test]
fn a_root_outside_the_temporary_directory_ends_with_status_1_and_creates_nothing() {
    let w = world(false);
    let outside = "/usr/share/cohost-binary-test-never-made";
    let mut run = spawn(command(&w, outside, &bin_path(&w)));
    let line = run.line(|l| l.contains("the dashboard cannot start"));
    assert!(line.contains("temporary directory"), "{line}");
    assert_eq!(run.wait(20), Some(1));
    assert!(!Path::new(outside).exists());
}

// @spec DSRV-PROC-002, DSRV-LOC-004, DASH-SHELL-UNL-001
#[test]
fn a_sigterm_after_a_normal_start_ends_the_binary_with_status_0() {
    let w = world(false);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    let link = run.line(|l| l.starts_with("Unlock this browser: "));
    assert!(link.contains(&format!("127.0.0.1:{}", w.port)), "{link}");
    assert_eq!(run.terminate_and_wait(), Some(0));
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", w.port)).is_ok(),
        "the listener is closed"
    );
}

// @spec DSRV-START-010, DSRV-START-008, DSRV-PROC-002
#[test]
fn a_sigterm_in_config_recovery_mode_ends_the_binary_with_status_0() {
    let w = world(true);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.contains("config recovery mode: invalid settings, "));
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(run.terminate_and_wait(), Some(0));
    assert!(std::net::TcpListener::bind(("127.0.0.1", w.port)).is_ok());
}

// @spec DSRV-START-011, DSRV-STK-002, DSRV-STK-005
#[test]
fn a_path_that_reaches_outside_the_temporary_directory_refuses_the_real_stack_in_both_modes_before_anything_binds()
 {
    for invalid in [false, true] {
        let w = world(invalid);
        // `/usr/bin` is outside the temporary directory: the refusal reads the entries and runs nothing.
        let path = format!("{}:/usr/bin", bin_path(&w));
        let mut run = spawn(command(&w, w.root.to_str().unwrap(), &path));
        run.line(|l| l.contains("COHOST_TEST_ENV is set") || l.contains("cannot build the stack"));
        assert_eq!(run.wait(20), Some(1), "invalid={invalid}");
        assert!(
            std::net::TcpListener::bind(("127.0.0.1", w.port)).is_ok(),
            "nothing bound"
        );
    }
}
