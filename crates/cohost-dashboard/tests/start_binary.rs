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
    world_logging(invalid, None)
}

/// `world`, with the store's `logging.level` set to `level` and its terminal form to `json`.
fn world_logging(invalid: bool, level: Option<&str>) -> World {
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
    if let Some(level) = level {
        for (k, v) in [("logging.level", level), ("logging.terminal", "json")] {
            s.set_key(k, &json!(v), &Default::default()).unwrap();
        }
    }
    let mut llm = s
        .sections()
        .unwrap()
        .get("llm")
        .and_then(|l| l.as_object().cloned())
        .unwrap_or_default();
    drop(s);
    if invalid {
        llm.insert("temperature".into(), json!(99));
        llm.insert("retired_key".into(), json!(true));
        raw_section(&root.join("data"), "llm", &serde_json::Value::Object(llm));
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

// @spec DSRV-LOC-004, DSRV-LOC-019, DSRV-LOC-020, DSRV-PROC-001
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

// @spec DSRV-PROC-004, DSRV-EMB-006
#[test]
fn a_port_the_binary_cannot_bind_ends_it_with_status_1_a_fatal_line_and_nothing_on_standard_error()
{
    let w = world(false);
    let squatter = std::net::TcpListener::bind(("127.0.0.1", w.port)).unwrap();
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    let line = run.line(|l| l.contains("dashboard cannot listen on"));
    assert!(line.contains(&format!("127.0.0.1:{}", w.port)), "{line}");
    assert_eq!(run.wait(20), Some(1));
    let mut err = String::new();
    std::io::Read::read_to_string(run.child.stderr.as_mut().unwrap(), &mut err).unwrap();
    assert_eq!(err, "", "nothing on standard error");
    drop(squatter);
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

// @spec DSRV-LOC-015
#[test]
fn the_binary_in_a_test_run_connects_to_the_redis_it_was_passed_and_to_no_other() {
    let w = world(false);
    // A listener of this test stands in for the bus: the binary's heartbeat connects to it, which shows the URL it was handed is the one used.
    let bus = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bus_port = bus.local_addr().unwrap().port();
    let (tx, accepted) = channel();
    std::thread::spawn(move || {
        if let Ok((conn, _)) = bus.accept() {
            let _ = tx.send(conn);
        }
    });
    let mut c = command(&w, w.root.to_str().unwrap(), &bin_path(&w));
    c.env("REDIS_URL", format!("redis://127.0.0.1:{bus_port}"));
    let mut run = spawn(c);
    run.line(|l| l.starts_with("Unlock this browser: "));
    let conn = accepted
        .recv_timeout(Duration::from_secs(30))
        .expect("the binary never connected to the Redis it was passed");
    assert_eq!(run.terminate_and_wait(), Some(0));
    drop(conn);
    // The listener that accepted is this test's own: with the thread's accept done, a second binary with no REDIS_URL at all starts and ends
    // cleanly, naming an address that refuses.
    let mut c = command(&w, w.root.to_str().unwrap(), &bin_path(&w));
    c.env_remove("REDIS_URL");
    let mut run = spawn(c);
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(run.terminate_and_wait(), Some(0));
}

/// Kills the fake `docker` the server's lifecycle action started, by the pid it wrote, and only when that process is the fake script of this
/// test (its command line names the script): the server is gone by then, so the fake is no child of anyone this test can wait for.
struct FakeDocker {
    pid_file: PathBuf,
    script: PathBuf,
}

impl FakeDocker {
    fn pid(&self) -> Option<libc::pid_t> {
        std::fs::read_to_string(&self.pid_file)
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// Whether `pid` is a live process whose command line names this test's script.
    fn is_ours_and_alive(&self, pid: libc::pid_t) -> bool {
        let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            return false;
        };
        let ours = cmdline
            .split(|b| *b == 0)
            .any(|arg| arg == self.script.to_str().unwrap().as_bytes());
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| {
                s.rsplit_once(')')
                    .map(|(_, rest)| rest.trim_start().chars().next())
            })
            .flatten();
        ours && state != Some('Z')
    }

    fn kill(&self) {
        if let Some(pid) = self.pid().filter(|p| self.is_ours_and_alive(*p)) {
            // SAFETY: the process is the fake script this test wrote, found by its command line just now.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

impl Drop for FakeDocker {
    fn drop(&mut self) {
        self.kill();
    }
}

// @spec DSRV-PROC-003, DSRV-PROC-009
#[test]
fn a_lifecycle_action_still_running_at_a_sigterm_is_not_waited_for_and_its_command_outlives_the_server()
 {
    let w = world(false);
    let bin = w.base.path().join("bin");
    let (pid_file, ready, hold) = (
        w.base.path().join("fake-docker.pid"),
        w.base.path().join("ready.fifo"),
        w.base.path().join("hold.fifo"),
    );
    for fifo in [&ready, &hold] {
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: `c` is a NUL-terminated path under this test's temporary directory.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }
    // An inert docker: `up` writes its pid, tells the test, then waits at most 25 s on a FIFO nobody writes (builtins only); every other
    // command answers an empty list.
    let script = bin.join("docker");
    std::fs::write(
        &script,
        format!(
            "#!/bin/bash\nfor a in \"$@\"; do\n  case \"$a\" in\n    up) echo $$ > '{pid}'; echo $$ > '{ready}'; exec 3<>'{hold}'; read -t 25 -u 3 _; exit 0;;\n    ps) echo '[]'; exit 0;;\n  esac\ndone\nexit 0\n",
            pid = pid_file.display(),
            ready = ready.display(),
            hold = hold.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let fake = FakeDocker {
        pid_file,
        script: script.clone(),
    };
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.starts_with("Unlock this browser: "));
    // The request is made on a thread of its own and its answer never read: the server is gone before the action ends.
    let port = w.port;
    std::thread::spawn(move || {
        use std::io::Write;
        let body = r#"{"mode":"resume"}"#;
        let request = format!(
            "POST /services/cortex/start HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        if let Ok(mut conn) = std::net::TcpStream::connect(("127.0.0.1", port)) {
            let _ = conn.write_all(request.as_bytes());
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut conn, &mut sink);
        }
    });
    // The fake tells the test through the FIFO when its `up` is running; the read is on a thread so the wait is bounded.
    let (told, running) = channel();
    std::thread::spawn(move || {
        let _ = told.send(std::fs::read_to_string(&ready));
    });
    let told = running
        .recv_timeout(Duration::from_secs(30))
        .expect("the lifecycle action never reached its docker command")
        .unwrap();
    let pid: libc::pid_t = told.trim().parse().unwrap();
    assert_eq!(fake.pid(), Some(pid));
    assert!(fake.is_ours_and_alive(pid), "the fake docker is running");
    let began = Instant::now();
    assert_eq!(run.terminate_and_wait(), Some(0), "{:#?}", run.seen);
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "the shutdown waited for the running action: {:?}",
        began.elapsed()
    );
    // The server's exit does not kill its child: Node leaves the `docker compose` it started running.
    assert!(
        fake.is_ours_and_alive(pid),
        "the server's exit killed the running command"
    );
    fake.kill();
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

/// Resets the two invalid keys of the damaged store through recovery mode's listener, one request at a time.
fn fix_invalid(port: u16) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let a = recovery_site::auth();
        for path in ["llm.retired_key", "llm.temperature"] {
            let state =
                recovery_site::json_of(&common::raw(port, "GET", "/recovery", &[], b"").await);
            let r = common::raw(
                port,
                "POST",
                "/recovery/reset",
                &[
                    ("content-type", "application/json"),
                    (a[0].0, a[0].1.as_str()),
                ],
                json!({"etag": state["etag"], "path": path})
                    .to_string()
                    .as_bytes(),
            )
            .await;
            assert_eq!(r.status, 200, "{}", r.text());
        }
    });
}

/// Runs the binary over a damaged store until recovery mode is left and normal operation is up, ends it with SIGTERM and answers every
/// standard output line and the text of the log file.
fn log_over_a_recovery(level: Option<&str>) -> (Vec<String>, String) {
    let w = world_logging(true, level);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.contains("config recovery mode: invalid settings, "));
    run.line(|l| l.starts_with("Unlock this browser: "));
    fix_invalid(w.port);
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(run.terminate_and_wait(), Some(0));
    while let Ok(l) = run.lines.try_recv() {
        run.seen.push(l);
    }
    let file = std::fs::read_to_string(w.root.join("data/logs/dashboard.log")).unwrap_or_default();
    (run.seen.clone(), file)
}

// @spec DSRV-START-014, DSRV-START-015, DSRV-START-023
#[test]
fn the_process_log_uses_the_stores_logging_section_after_recovery_mode_made_it_usable_and_writes_each_entry_once()
 {
    // With no `logging` section stored the default level is `info`: normal operation's start line is written once to each output.
    let (out, file) = log_over_a_recovery(None);
    let online = |lines: &[String]| {
        lines
            .iter()
            .filter(|l| l.contains("dashboard online: "))
            .count()
    };
    assert_eq!(online(&out), 1, "{out:#?}");
    assert_eq!(
        file.lines()
            .filter(|l| l.contains("dashboard online: "))
            .count(),
        1,
        "{file}"
    );

    // With `logging.level` set to `warn` in the store, no info line is written after recovery mode, to either output.
    let (out, file) = log_over_a_recovery(Some("warn"));
    assert!(
        out.iter()
            .any(|l| l.contains("config recovery mode: invalid settings, ")),
        "{out:#?}"
    );
    assert_eq!(online(&out), 0, "{out:#?}");
    // Recovery mode itself logs at the defaults, its `info` lines included; what follows its last line is the store's settings.
    let after = |text: &str| -> String {
        let all: Vec<&str> = text.lines().collect();
        let left = all
            .iter()
            .position(|l| l.contains("leaving config recovery mode"))
            .unwrap_or_else(|| panic!("recovery mode was not left: {text}"));
        all[left + 1..].join("\n")
    };
    let infos = |text: &str| {
        text.lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|e| e["level"].as_i64().is_some_and(|n| n < 40))
            .count()
    };
    assert_eq!(infos(&after(&out.join("\n"))), 0, "{out:#?}");
    // The sink still writes what the level lets through: the feed's warning about the Redis nothing listens on.
    assert!(after(&out.join("\n")).contains("\"level\":40"), "{out:#?}");
    assert_eq!(infos(&after(&file)), 0, "{file}");
}

// @spec DSRV-START-013
#[test]
fn the_process_log_of_a_usable_store_uses_its_logging_section_from_the_first_line() {
    let w = world_logging(false, Some("warn"));
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(run.terminate_and_wait(), Some(0));
    while let Ok(l) = run.lines.try_recv() {
        run.seen.push(l);
    }
    let entries: Vec<serde_json::Value> = run
        .seen
        .iter()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert!(!entries.is_empty(), "{:#?}", run.seen);
    assert!(
        entries.iter().all(|e| e["level"].as_i64().unwrap() >= 40),
        "{:#?}",
        run.seen
    );
    let file = std::fs::read_to_string(w.root.join("data/logs/dashboard.log")).unwrap_or_default();
    assert!(file.lines().all(|l| !l.contains("\"level\":30")), "{file}");
}
