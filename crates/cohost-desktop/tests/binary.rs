//! The app's windowless binary `cohost` over a real process (DSRV-LOC-001, -002, -004, DSRV-PROC-002, DSRV-START-010, -011, DESK-PROC-001,
//! DESK-PROC-010, DESK-HEAD-007): the locations come from `COHOST_TEST_ROOT` alone, every one under a fresh temporary directory; `PATH` is
//! one temporary directory holding an inert `docker`, so the stack the binary names can reach nothing real; the store, the key and the token
//! are fake. Every run sets `COHOST_TEST_ENV`, so the armed binary is a test run. A signal goes only to the child a test spawned, by its
//! process id, and every child is killed and reaped on every path.
mod common;
use cohost_store::store::{Profile, Store, StoreOptions};
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use common::TOKEN;

/// Writes a stored section document as it is, past the store's checks, and bumps the revision.
fn raw_section(data: &Path, path: &str, doc: &serde_json::Value) {
    let db = rusqlite::Connection::open(cohost_store::paths::store_file(data)).unwrap();
    db.execute(
        "INSERT INTO sections (path, doc, updated_at) VALUES (?, ?, ?) ON CONFLICT (path) DO UPDATE SET doc = excluded.doc",
        (path, doc.to_string(), "2000-01-01T00:00:00Z"),
    )
    .unwrap();
    db.execute(
        "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'",
        [],
    )
    .unwrap();
}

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

/// A checkout root in a fresh temporary directory with a seeded store, a token and free ports, and a `bin` holding an inert `docker`.
fn world(invalid: bool) -> World {
    world_logging(invalid, None)
}

/// `world`, with the store's `logging.level` set to `level` and its terminal form to `json`.
fn world_logging(invalid: bool, level: Option<&str>) -> World {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("ws");
    let keys = root.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    // The checkout's Compose and container files, as stubs, so the stack can write its runtime copy (CTRL-STACK-062).
    for (rel, text) in [
        ("docker-compose.yml", "name: cohost\nservices: {}\n"),
        ("docker-compose.gpu.yml", "services: {}\n"),
        ("docker-compose.build.yml", "services: {}\n"),
        ("docker/tts-pocket/entrypoint.sh", "#!/bin/sh\n"),
        ("docker/stt-nemotron/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/Dockerfile", "FROM scratch\n"),
    ] {
        std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
        std::fs::write(root.join(rel), text).unwrap();
    }
    std::fs::set_permissions(&keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let mut o = StoreOptions::new(&root.join("data"));
    o.key_file = Some(keys.join("master.key"));
    o.profile = Profile::Dashboard;
    o.seed_dir = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config"));
    o.warn = Some(Box::new(|_| {}));
    let mut s = Store::open(&o).unwrap();
    s.set_token(cohost_store::token::NewToken::Given(TOKEN))
        .unwrap();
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

/// The only place the binary is named: it starts with nothing of the caller's environment and with the test environment set.
fn base_command() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cohost"));
    c.env_clear().env("COHOST_TEST_ENV", "1");
    c
}

/// The binary with an environment built here, holding nothing of the caller's.
fn command(w: &World, root: &str, path: &str) -> Command {
    let mut c = base_command();
    c.env("PATH", path)
        .env("HOME", w.base.path())
        .env("TMPDIR", w.base.path())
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

// @spec DSRV-LOC-004, DSRV-LOC-019, DSRV-LOC-020, DSRV-PROC-001, DESK-PROC-015
#[test]
fn a_test_run_with_no_root_named_ends_with_status_1_a_fatal_line_and_the_nonce_warning_before_anything_is_touched()
 {
    let w = world(false);
    let empty = w.base.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let mut c = command(&w, "", &bin_path(&w));
    c.env_remove("COHOST_TEST_ROOT").current_dir(&empty);
    let mut run = spawn(c);
    let line = run.line(|l| l.contains("the dashboard cannot start"));
    assert!(line.contains("checkout root"), "{line}");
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
    // The app's own warning (DESK-PROC-015), the one thing it adds to the old binary's output: the raise nonce file has no directory to be
    // written in when the data directory is not named (DESK-PROC-015, DESK-PROC-019); DESK-PROC-018 says the app writes nothing of its own when the start fails, which the two specs leave open for this case.
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.starts_with("cohost: no raise nonce file was written"),
        "{err}"
    );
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
fn a_port_the_binary_cannot_bind_ends_it_with_status_1_a_fatal_line_and_the_cause_on_standard_error()
 {
    let w = world(false);
    let squatter = std::net::TcpListener::bind(("127.0.0.1", w.port)).unwrap();
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    let line = run.line(|l| l.contains("dashboard cannot listen on"));
    assert!(line.contains(&format!("127.0.0.1:{}", w.port)), "{line}");
    assert_eq!(run.wait(20), Some(1));
    let mut err = String::new();
    std::io::Read::read_to_string(run.child.stderr.as_mut().unwrap(), &mut err).unwrap();
    // The app writes the cause of each listener that did not bind to standard error, one line each (DESK-PROC-004).
    assert!(
        err.starts_with(&format!("port {}: ", w.port)) && err.lines().count() == 1,
        "{err}"
    );
    drop(squatter);
}

// @spec DSRV-PROC-002, DSRV-LOC-004, DASH-SHELL-UNL-001
#[test]
fn a_sigterm_after_a_normal_start_ends_the_binary_with_status_143() {
    let w = world(false);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    let link = run.line(|l| l.starts_with("Unlock this browser: "));
    assert!(link.contains(&format!("127.0.0.1:{}", w.port)), "{link}");
    assert_eq!(run.terminate_and_wait(), Some(143));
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
    assert_eq!(run.terminate_and_wait(), Some(143));
    drop(conn);
    // The listener that accepted is this test's own: with the thread's accept done, a second binary with no REDIS_URL at all starts and ends
    // cleanly, naming an address that refuses.
    let mut c = command(&w, w.root.to_str().unwrap(), &bin_path(&w));
    c.env_remove("REDIS_URL");
    let mut run = spawn(c);
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(run.terminate_and_wait(), Some(143));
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
    assert_eq!(run.terminate_and_wait(), Some(143), "{:#?}", run.seen);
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
fn a_sigterm_in_config_recovery_mode_ends_the_binary_with_status_143() {
    let w = world(true);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.contains("config recovery mode: invalid settings, "));
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(run.terminate_and_wait(), Some(143));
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
    rt.block_on(common::fix_invalid(port));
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
    assert_eq!(run.terminate_and_wait(), Some(143));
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
    assert_eq!(run.terminate_and_wait(), Some(143));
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

// @spec DESK-PROC-001, DSRV-CUT-008, DASH-SRV-CTRL-012
#[test]
fn a_bad_argument_writes_the_usage_to_standard_error_and_exits_2_before_the_store_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    for a in [
        &["--bogus"][..],
        &["--host"],
        &["--host", "not a host"],
        &["--open"],
        &["--advanced", "--advanced"],
    ] {
        let out = base_command()
            .args(a)
            .env("COHOST_DATA_DIR", &data)
            .env("COHOST_KEY_FILE", dir.path().join("master.key"))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{a:?}: {stderr}");
        let lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(lines.len(), 2, "{a:?}: {stderr}");
        assert!(lines[0].starts_with("cohost: "), "{stderr}");
        assert_eq!(lines[1], cohost_desktop::args::USAGE);
        assert!(out.stdout.is_empty());
        assert!(!data.exists(), "the settings store was not opened");
    }
}

// @spec DSRV-RTE-039, DSRV-RTE-040, DSRV-LOC-001, DSRV-PROC-001
#[test]
fn the_binary_in_the_test_environment_without_a_root_refuses_before_it_opens_the_store() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
    let data = dir.path().join("data");
    for named in [None, Some("")] {
        let mut cmd = base_command();
        cmd.current_dir(dir.path())
            .env("COHOST_DATA_DIR", &data)
            .env("COHOST_KEY_FILE", dir.path().join("master.key"));
        if let Some(root) = named {
            cmd.env("COHOST_TEST_ROOT", root);
        }
        let out = cmd.output().unwrap();
        // The refusal is a `fatal` line of the server's log, on standard output (DSRV-PROC-001).
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(1), "{stdout}");
        assert!(
            stdout.contains("COHOST_TEST_ENV") && stdout.contains("COHOST_TEST_ROOT"),
            "{stdout}"
        );
        // Standard error holds the app's one warning that no raise nonce file could be written (DESK-PROC-015), and nothing else.
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(
            stderr.starts_with("cohost: no raise nonce file was written"),
            "{stderr}"
        );
        assert!(!data.exists(), "the settings store was not opened");
    }
}

// @spec DSRV-STK-002
#[test]
fn the_binary_in_a_test_run_refuses_a_path_the_guard_cannot_accept_and_starts_nothing() {
    let w = world(false);
    // No real directory is named, and nothing on the PATH but the inert `docker` is executable: a guard that failed could reach no program.
    let gone = "/nonexistent-cohost-guard-test/bin";
    let path = format!("{}:{gone}", bin_path(&w));
    let out = command(&w, w.root.to_str().unwrap(), &path)
        .output()
        .unwrap();
    // The refusal is a line of the server's log on standard output (DSRV-PROC-004).
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("cannot build the stack"), "{stdout}");
    assert!(stdout.contains("COHOST_TEST_ENV"), "{stdout}");
    assert!(stdout.contains(gone), "{stdout}");
    assert!(out.stderr.is_empty());
}

// @spec DESK-HEAD-007, DESK-HEAD-001, DESK-PROC-002
#[test]
fn the_windowless_binary_runs_headless_with_one_warning_the_unlock_line_on_standard_output_and_no_node_process()
 {
    let w = world(false);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    let link = run.line(|l| l.starts_with("Unlock this browser: "));
    assert!(link.contains(&format!("127.0.0.1:{}", w.port)), "{link}");
    // Its children are the ones the stack names, none of them Node.
    let children = std::fs::read_to_string(format!("/proc/{0}/task/{0}/children", run.child.id()))
        .unwrap_or_default();
    for pid in children.split_whitespace() {
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        assert!(!comm.trim().starts_with("node"), "a Node process: {comm}");
    }
    assert_eq!(run.terminate_and_wait(), Some(143));
    let mut err = String::new();
    std::io::Read::read_to_string(run.child.stderr.as_mut().unwrap(), &mut err).unwrap();
    let warnings: Vec<&str> = err.lines().filter(|l| l.contains("window")).collect();
    assert_eq!(warnings.len(), 1, "one headless warning: {err}");
    assert!(warnings[0].starts_with("cohost: "), "{err}");
    assert!(
        !err.contains("unlock?n="),
        "the warning never holds the link: {err}"
    );
}

// @spec DESK-PROC-010
#[test]
fn a_sigint_ends_the_binary_with_status_130() {
    let w = world(false);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.starts_with("Unlock this browser: "));
    // SAFETY: the pid is a child this test spawned and has not reaped.
    assert_eq!(
        unsafe { libc::kill(run.child.id() as libc::pid_t, libc::SIGINT) },
        0
    );
    assert_eq!(run.wait(20), Some(130));
}

// ------------------------------------------------------------------------------------------------------------------ the host helper

/// One request to the binary on a connection of its own: the status and the body.
fn http(port: u16, method: &str, path: &str, token: bool) -> (u16, String) {
    use std::io::{Read, Write};
    let auth = if token {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let mut conn = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    conn.write_all(request.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = conn.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status line: {text:?}"));
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body)
}

fn helper_entry(port: u16) -> serde_json::Value {
    let (status, body) = http(port, "GET", "/helpers", false);
    assert_eq!(status, 200, "{body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["helpers"][0].clone()
}

/// A fake desktop audio helper where the binary looks for it in a test run, `target/release/cohost-desktop-audio` under the test
/// root: a shell script of builtins that records its arguments, its standard input and its environment in its working directory,
/// writes a line to each output, and ends with status 0 on SIGTERM. It opens no audio device and reaches nothing.
fn fake_helper(w: &World) -> PathBuf {
    let program = w.root.join("target/release/cohost-desktop-audio");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(
        &program,
        "#!/bin/sh\n\
         trap 'echo term > helper.term; echo stopping; exit 0' TERM\n\
         echo $$ > helper.pid\n\
         printf '%s\\n' \"$@\" > helper.args\n\
         export -p > helper.env\n\
         IFS= read -r key\n\
         printf '%s' \"$key\" > helper.stdin\n\
         if IFS= read -r more; then echo more > helper.extra; fi\n\
         echo 'capturing fake'\n\
         echo 'a line on standard error' >&2\n\
         echo ready > helper.ready\n\
         while :; do /bin/sleep 0.05; done\n",
    )
    .unwrap();
    std::fs::set_permissions(
        &program,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    program
}

fn until_file(path: &Path) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(Instant::now() < end, "{} never appeared", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the process `pid` has ended: gone, or a zombie that only waits to be reaped.
fn ended(pid: libc::pid_t) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => true,
        Ok(stat) => stat
            .rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with('Z')),
    }
}

fn stored_listener_key(w: &World) -> String {
    let mut o = StoreOptions::new(&w.root.join("data"));
    o.key_file = Some(w.root.join("keys/master.key"));
    o.warn = Some(Box::new(|_| {}));
    Store::open(&o)
        .unwrap()
        .ears_listener_key()
        .unwrap()
        .expect("a store with a token holds a listener key")
}

// @spec DSRV-HLP-002, DSRV-HLP-003, DSRV-HLP-004, DASH-HOST-HELPER-004, DASH-HOST-HELPER-005, DASH-HOST-HELPER-007
#[test]
fn the_binary_starts_the_helper_with_the_key_on_standard_input_alone_reads_both_outputs_and_stops_it_with_sigterm()
 {
    let w = world_logging(false, Some("info"));
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.starts_with("Unlock this browser: "));
    // Not built yet: the place the binary looks for it, under its test root.
    let program = w.root.join("target/release/cohost-desktop-audio");
    let e = helper_entry(w.port);
    assert_eq!(e["state"], "unavailable");
    assert_eq!(
        e["detail"],
        format!(
            "the desktop audio helper is not built: {}",
            program.display()
        )
    );
    assert_eq!(
        http(w.port, "POST", "/helpers/desktop-audio/start", true).0,
        503
    );
    fake_helper(&w);
    assert_eq!(helper_entry(w.port)["state"], "stopped");
    assert_eq!(
        http(w.port, "POST", "/helpers/desktop-audio/start", false).0,
        401
    );
    let (status, body) = http(w.port, "POST", "/helpers/desktop-audio/start", true);
    assert_eq!(status, 200, "{body}");
    until_file(&w.root.join("data/helper.ready"));
    let pid: u64 = until_file(&w.root.join("data/helper.pid"))
        .trim()
        .parse()
        .unwrap();
    let started: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(started, json!({"ok": true, "state": "running", "pid": pid}));
    // The key reached the helper on standard input, which was then closed, and nowhere else.
    let key = stored_listener_key(&w);
    assert_eq!(
        std::fs::read_to_string(w.root.join("data/helper.stdin")).unwrap(),
        key
    );
    assert!(
        !w.root.join("data/helper.extra").exists(),
        "one line, then the end of the input"
    );
    let args = std::fs::read_to_string(w.root.join("data/helper.args")).unwrap();
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        [
            "--key-stdin",
            "--redis-url",
            "redis://127.0.0.1:1",
            "--prefix",
            "cohost",
            "--url",
            "http://127.0.0.1:8765/audio?source=desktop",
        ]
    );
    let env = std::fs::read_to_string(w.root.join("data/helper.env")).unwrap();
    assert!(
        !args.contains(&key) && !env.contains(&key),
        "the key is in no argument and no variable"
    );
    assert!(
        env.contains("COHOST_TEST_ENV"),
        "the helper has the dashboard's own environment"
    );
    // Its working directory is the data directory: the files it wrote by relative names are there.
    let e = helper_entry(w.port);
    assert_eq!(
        (e["state"].as_str(), e["pid"].as_u64()),
        (Some("running"), Some(pid))
    );
    // Both outputs are logged line by line.
    run.line(|l| l.contains("desktop-audio | capturing fake"));
    let (status, body) = http(w.port, "POST", "/helpers/desktop-audio/stop", true);
    assert_eq!(
        (status, body.as_str()),
        (200, r#"{"ok":true,"state":"stopped"}"#)
    );
    assert_eq!(
        std::fs::read_to_string(w.root.join("data/helper.term"))
            .unwrap()
            .trim(),
        "term"
    );
    assert!(
        ended(pid as libc::pid_t),
        "the helper was reaped before the answer"
    );
    let e = helper_entry(w.port);
    assert_eq!(e["state"], "stopped");
    assert_eq!(
        (e["last"]["ok"].as_bool(), e["last"]["exitCode"].as_i64()),
        (Some(true), Some(0))
    );
    let detail = e["last"]["detail"].as_str().unwrap();
    for line in ["capturing fake", "a line on standard error", "stopping"] {
        assert!(detail.lines().any(|l| l == line), "{line} in {detail:?}");
    }
    assert_eq!(run.terminate_and_wait(), Some(143));
    assert!(
        run.seen.iter().all(|l| !l.contains(&key))
            && !body.contains(&key)
            && !e.to_string().contains(&key),
        "the key is in no log line and no answer"
    );
}

// @spec DASH-HOST-HELPER-010, DSRV-HLP-006
#[test]
fn a_sigterm_to_the_binary_stops_the_running_helper_before_the_binary_ends() {
    let w = world(false);
    fake_helper(&w);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(
        http(w.port, "POST", "/helpers/desktop-audio/start", true).0,
        200
    );
    until_file(&w.root.join("data/helper.ready"));
    let pid: libc::pid_t = until_file(&w.root.join("data/helper.pid"))
        .trim()
        .parse()
        .unwrap();
    assert_eq!(run.terminate_and_wait(), Some(143), "{:#?}", run.seen);
    assert!(
        w.root.join("data/helper.term").exists(),
        "the helper was sent SIGTERM"
    );
    assert!(ended(pid), "the helper ended before the binary did");
}

// @spec DASH-HOST-HELPER-010, DSRV-HLP-004
#[test]
fn a_binary_that_is_killed_leaves_no_helper_behind_the_system_sends_it_sigterm() {
    let w = world(false);
    fake_helper(&w);
    let mut run = spawn(command(&w, w.root.to_str().unwrap(), &bin_path(&w)));
    run.line(|l| l.starts_with("Unlock this browser: "));
    assert_eq!(
        http(w.port, "POST", "/helpers/desktop-audio/start", true).0,
        200
    );
    until_file(&w.root.join("data/helper.ready"));
    let pid: libc::pid_t = until_file(&w.root.join("data/helper.pid"))
        .trim()
        .parse()
        .unwrap();
    assert!(!ended(pid));
    // SIGKILL: the binary runs no stop of its own.
    run.child.kill().unwrap();
    run.child.wait().unwrap();
    assert_eq!(until_file(&w.root.join("data/helper.term")).trim(), "term");
    let end = Instant::now() + Duration::from_secs(30);
    while !ended(pid) {
        assert!(Instant::now() < end, "the helper outlived the binary");
        std::thread::sleep(Duration::from_millis(20));
    }
}
