//! The logging sink (DSRV-PROC-001) against the TypeScript logger: `golden/json-cases.json` and `golden/pretty-cases.json` hold
//! what `createLogger` and `formatPretty` wrote for the same entries (captured by `golden/capture.mts`), and the file, redaction and
//! level cases are ported from `packages/config/test/logging.test.ts` (CFG-LOG-002 to -016, -020, -021, -023, -024).
use cohost_dashboard::logging::{
    Level, LogFile, LoggingSettings, Sink, SinkOptions, TerminalOut, escape_terminal,
    format_pretty, local_clock, redact,
};
use serde_json::{Map, Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const TIME: i64 = 1_764_079_402_517; // 2025-11-25T14:03:22.517Z, the time every golden line holds

#[derive(Default)]
struct Capture {
    text: Mutex<String>,
    tty: bool,
}

impl TerminalOut for Capture {
    fn write(&self, text: &str) {
        self.text.lock().unwrap().push_str(text);
    }
    fn is_tty(&self) -> bool {
        self.tty
    }
}

impl Capture {
    fn text(&self) -> String {
        self.text.lock().unwrap().clone()
    }
}

/// `HH:MM:SS.mmm` in UTC, the zone the goldens were captured in.
fn utc(ms: i64) -> String {
    let s = ms.div_euclid(1000);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s.div_euclid(3600) % 24,
        s.div_euclid(60) % 60,
        s % 60,
        ms.rem_euclid(1000)
    )
}

fn settings(section: Value) -> LoggingSettings {
    LoggingSettings::from_section(Some(&section))
}

struct Rig {
    _dir: tempfile::TempDir,
    data: PathBuf,
    out: Arc<Capture>,
    sink: Arc<Sink>,
}

impl Rig {
    fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }
    fn file(&self, service: &str) -> PathBuf {
        self.logs().join(format!("{service}.log"))
    }
}

fn rig_with(section: Value, tty: bool, file: bool, service: &str) -> Rig {
    rig_colour(section, tty, file, service, false)
}

fn rig_colour(section: Value, tty: bool, file: bool, service: &str, no_color: bool) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let out = Arc::new(Capture {
        tty,
        ..Capture::default()
    });
    let mut o = SinkOptions::new(service, settings(section), data.clone(), out.clone());
    o.pid = 1;
    o.hostname = "h".into();
    o.clock = Arc::new(|| TIME);
    o.local_clock = utc;
    o.no_color = no_color;
    o.file = file;
    let sink = Sink::new(o);
    Rig {
        _dir: dir,
        data,
        out,
        sink,
    }
}

fn rig(section: Value) -> Rig {
    rig_with(section, false, true, "dashboard")
}

fn fields(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn level_of(name: &str) -> Level {
    match name {
        "trace" => Level::Trace,
        "debug" => Level::Debug,
        "info" => Level::Info,
        "warn" => Level::Warn,
        "error" => Level::Error,
        _ => Level::Fatal,
    }
}

fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn big(n: usize) -> String {
    "x".repeat(n)
}

/// What the directory and the terminal hold, as `golden/capture.mts` records it: the log directory's names (`null` when it is not a
/// directory), each log file's lines (the message and the length of a `big` or `huge` field, or the line itself when it is not JSON, or `["<directory>"]` for a name that is a directory),
/// and the warnings written to the terminal, with the data directory named `<data>`.
fn snapshot(r: &Rig) -> Value {
    let logs = r.logs();
    let names: Option<Vec<String>> = logs.is_dir().then(|| {
        let mut n: Vec<String> = fs::read_dir(&logs)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        n.sort();
        n
    });
    let mut files = Map::new();
    for name in names.iter().flatten() {
        if logs.join(name).is_dir() {
            files.insert(name.clone(), json!(["<directory>"]));
            continue;
        }
        let text = fs::read_to_string(logs.join(name)).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| match serde_json::from_str::<Value>(l) {
                Ok(Value::Object(e)) => {
                    let len = |k: &str| e.get(k).and_then(Value::as_str).map(str::len);
                    match len("big").or_else(|| len("huge")) {
                        Some(n) => json!({"msg": e["msg"], "big": n}),
                        None => json!({"msg": e["msg"]}),
                    }
                }
                _ => json!(l),
            })
            .collect();
        files.insert(name.clone(), Value::Array(lines));
    }
    let data = r.data.to_str().unwrap();
    let warnings: Vec<Value> = r
        .out
        .text()
        .lines()
        .filter(|l| l.contains("\"msg\":\"cannot "))
        .map(|l| {
            let e: Value = serde_json::from_str(l).unwrap();
            json!({"level": e["level"], "name": e["name"], "msg": e["msg"].as_str().unwrap().replace(data, "<data>")})
        })
        .collect();
    json!({"names": names, "files": files, "warnings": warnings})
}

// @spec DSRV-PROC-001, CFG-LOG-012, CFG-LOG-013, CFG-LOG-014, CFG-LOG-015, CFG-LOG-016, CFG-LOG-020, CFG-LOG-021, CFG-LOG-022
#[test]
fn the_log_file_ends_as_the_typescript_loggers_ends_after_each_scenario_of_the_golden_file() {
    let scenarios: Vec<Value> =
        serde_json::from_str(include_str!("golden/file-cases.json")).unwrap();
    assert!(scenarios.len() >= 8);
    let root = unsafe { libc::geteuid() } == 0;
    for sc in &scenarios {
        let name = sc["name"].as_str().unwrap();
        let steps = sc["steps"].as_array().unwrap();
        if root && steps.iter().any(|s| s["op"] == "chmod") {
            continue; // root ignores directory permissions
        }
        let r = rig_with(
            sc["settings"].clone(),
            false,
            sc["file"].as_bool().unwrap_or(true),
            "dashboard",
        );
        let mut outcomes = Vec::new();
        for step in steps {
            let path = || r.data.join(step["path"].as_str().unwrap());
            match step["op"].as_str().unwrap() {
                "emit" => {
                    let mut f = Map::new();
                    if let Some(kb) = step["kb"].as_u64() {
                        f.insert("big".into(), big(kb as usize * 1024).into());
                    }
                    let level = step["level"].as_str().unwrap_or("info");
                    r.sink
                        .emit(level_of(level), &f, step["msg"].as_str().unwrap());
                }
                "write" => {
                    fs::create_dir_all(path().parent().unwrap()).unwrap();
                    fs::write(path(), step["text"].as_str().unwrap()).unwrap();
                }
                "mkdir" => fs::create_dir_all(path()).unwrap(),
                "rmrf" => {
                    if path().is_dir() {
                        fs::remove_dir_all(path()).unwrap();
                    } else {
                        let _ = fs::remove_file(path());
                    }
                }
                "chmod" => {
                    let mode = u32::from_str_radix(step["mode"].as_str().unwrap(), 8).unwrap();
                    fs::set_permissions(path(), fs::Permissions::from_mode(mode)).unwrap();
                }
                "snapshot" => outcomes.push(snapshot(&r)),
                other => panic!("{other}"),
            }
        }
        let _ = fs::set_permissions(r.logs(), fs::Permissions::from_mode(0o755));
        assert_eq!(
            Value::Array(outcomes),
            sc["outcomes"],
            "{name}: the directory and the terminal after each snapshot"
        );
    }
}

// @spec DSRV-PROC-001, CFG-LOG-011, CFG-LOG-012, CFG-LOG-024
#[test]
fn the_json_line_is_the_one_pino_writes_for_the_same_entry() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("golden/json-cases.json")).unwrap();
    assert!(cases.len() >= 10);
    let r = rig(json!({"level": "trace", "terminal": "json"}));
    let mut expected = String::new();
    for c in &cases {
        r.sink.emit(
            level_of(c["level"].as_str().unwrap()),
            &fields(c["fields"].clone()),
            c["msg"].as_str().unwrap(),
        );
        expected += c["line"].as_str().unwrap();
        expected += "\n";
    }
    assert_eq!(r.out.text(), expected, "the terminal's json form");
    assert_eq!(
        fs::read_to_string(r.file("dashboard")).unwrap(),
        expected,
        "the file holds the same lines"
    );
}

// @spec DSRV-PROC-001, CFG-LOG-005, CFG-LOG-006, CFG-LOG-007, CFG-LOG-008, CFG-LOG-009, CFG-LOG-010
#[test]
fn the_pretty_form_is_the_one_the_typescript_formatter_prints() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("golden/pretty-cases.json")).unwrap();
    assert!(cases.len() >= 15);
    for c in &cases {
        let input = c["input"].as_str().unwrap();
        assert_eq!(
            format_pretty(input, false, &utc),
            c["plain"].as_str().unwrap(),
            "{input:?}"
        );
        assert_eq!(
            format_pretty(input, true, &utc),
            c["colour"].as_str().unwrap(),
            "{input:?} (colour)"
        );
    }
}

// @spec DSRV-PROC-001, CFG-LOG-005, CFG-LOG-006, CFG-LOG-007
#[test]
fn the_pretty_terminal_prints_the_entry_and_the_file_keeps_the_json_line() {
    let r = rig(json!({"level": "info", "terminal": "pretty"}));
    r.sink.emit(
        Level::Info,
        &fields(json!({"url": "http://127.0.0.1:3000", "lanPort": 3001})),
        "dashboard online",
    );
    r.sink.emit(Level::Debug, &Map::new(), "below the level");
    assert_eq!(
        r.out.text(),
        "14:03:22.517 INFO  dashboard: dashboard online url=http://127.0.0.1:3000 lanPort=3001\n"
    );
    let file = lines(&r.file("dashboard"));
    assert_eq!(
        file.len(),
        1,
        "an entry below the level is in neither output"
    );
    assert_eq!(file[0]["msg"], "dashboard online");
}

// @spec DSRV-PROC-001, CFG-LOG-005
#[test]
fn the_local_clock_is_hours_minutes_seconds_and_milliseconds() {
    let shape = local_clock(TIME);
    let b = shape.as_bytes();
    assert_eq!(b.len(), 12, "{shape}");
    assert!(b[2] == b':' && b[5] == b':' && b[8] == b'.', "{shape}");
    assert!(shape.ends_with(".517"), "{shape}");
}

// @spec DSRV-PROC-001, CFG-LOG-009
#[test]
fn the_level_name_is_coloured_only_on_a_tty_with_no_color_unset_or_empty() {
    let line = |tty, no_color| {
        let r = rig_colour(json!({}), tty, false, "dashboard", no_color);
        r.sink.emit(Level::Info, &Map::new(), "hi");
        r.out.text()
    };
    assert_eq!(
        line(true, false),
        "14:03:22.517 \u{1b}[32mINFO\u{1b}[39m  dashboard: hi\n"
    );
    assert_eq!(line(true, true), "14:03:22.517 INFO  dashboard: hi\n");
    assert_eq!(line(false, false), "14:03:22.517 INFO  dashboard: hi\n");
}

// @spec DSRV-PROC-001, CFG-LOG-010
#[test]
fn control_characters_and_bidirectional_controls_print_as_escapes_keeping_the_tab() {
    assert_eq!(
        escape_terminal("a\u{1b}[2Jb\u{7}c\td\u{85}e\u{202e}f\u{2066}g\u{7f}"),
        "a\\u001b[2Jb\\u0007c\td\\u0085e\\u202ef\\u2066g\\u007f"
    );
    assert_eq!(escape_terminal("plain é 日本"), "plain é 日本");
}

// @spec DSRV-PROC-001, CFG-LOG-024
#[test]
fn the_values_of_credential_fields_are_censored_at_any_depth_in_both_outputs_and_the_caller_keeps_its_value()
 {
    let input = json!({
        "token": "t", "Authorization": "a", "password": "p", "api_key": "k", "apiKey": "k1", "apikey": "k2", "secret": {"x": 1}, "COOKIE": "c",
        "req": {"headers": {"Authorization": "Bearer z", "accept": "all"}},
        "cfg": {"llm": {"openai": {"api_key": "sk"}}},
        "list": [{"cookie": "c1", "ok": 1}, [{"password": "p2"}]],
        "other": "kept",
    });
    let before = input.clone();
    let out = redact(&input);
    assert_eq!(input, before, "the caller's value is untouched");
    assert_eq!(out["token"], "[Redacted]");
    assert_eq!(out["Authorization"], "[Redacted]");
    assert_eq!(out["password"], "[Redacted]");
    assert_eq!(out["api_key"], "[Redacted]");
    assert_eq!(out["apikey"], "[Redacted]");
    assert_eq!(out["secret"], "[Redacted]");
    assert_eq!(out["COOKIE"], "[Redacted]");
    assert_eq!(out["req"]["headers"]["Authorization"], "[Redacted]");
    assert_eq!(out["req"]["headers"]["accept"], "all");
    assert_eq!(out["cfg"]["llm"]["openai"]["api_key"], "[Redacted]");
    assert_eq!(out["list"][0]["cookie"], "[Redacted]");
    assert_eq!(out["list"][0]["ok"], 1);
    assert_eq!(out["list"][1][0]["password"], "[Redacted]");
    assert_eq!(out["other"], "kept");
    assert_eq!(
        out["apiKey"], "[Redacted]",
        "`apiKey` is `apikey` compared case-insensitively"
    );
    let r = rig(json!({"terminal": "json"}));
    r.sink.emit(Level::Info, &fields(input), "x");
    for text in [
        r.out.text(),
        fs::read_to_string(r.file("dashboard")).unwrap(),
    ] {
        for secret in ["Bearer z", "\"sk\"", "\"p2\"", "\"c1\""] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}

// @spec DSRV-PROC-001, CFG-LOG-002, CFG-LOG-003, CFG-LOG-004
#[test]
fn the_settings_come_from_the_section_and_a_bad_or_missing_one_gives_the_defaults() {
    let defaults = LoggingSettings::from_section(None);
    assert_eq!(defaults.level, Some(Level::Info));
    assert_eq!(
        defaults.terminal,
        cohost_dashboard::logging::Terminal::Pretty
    );
    assert_eq!(
        (
            defaults.file.enabled,
            defaults.file.max_size_mb,
            defaults.file.max_files
        ),
        (true, 10, 3)
    );
    assert_eq!(settings(json!({})), defaults);
    assert_eq!(
        settings(json!({"level": "", "terminal": ""})),
        defaults,
        "blank values take their defaults"
    );
    assert_eq!(
        settings(json!({"level": null, "file": {"max_files": null}})),
        defaults,
        "a key written with no value takes its default"
    );
    let s = settings(
        json!({"level": "debug", "terminal": "json", "file": {"enabled": false, "max_size_mb": 1, "max_files": 2}}),
    );
    assert_eq!(
        (
            s.level,
            s.file.enabled,
            s.file.max_size_mb,
            s.file.max_files
        ),
        (Some(Level::Debug), false, 1, 2)
    );
    assert_eq!(settings(json!({"level": "silent"})).level, None);
    for bad in [
        json!({"level": "verbose"}),
        json!({"terminal": "colour"}),
        json!({"file": {"enabled": "yes"}}),
        json!({"file": {"max_size_mb": 0}}),
        json!({"file": {"max_size_mb": 1025}}),
        json!({"file": {"max_size_mb": 1.5}}),
        json!({"file": {"max_files": 51}}),
        json!("a string"),
    ] {
        assert_eq!(
            settings(bad.clone()),
            defaults,
            "{bad}: the whole section falls back"
        );
    }
}

// @spec DSRV-PROC-001, CFG-LOG-012
#[test]
fn the_logs_directory_is_0755_and_the_file_0644_and_each_entry_is_in_the_file_when_the_call_returns()
 {
    let r = rig(json!({}));
    r.sink
        .emit(Level::Info, &fields(json!({"n": 1})), "last words");
    let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(r.logs()), 0o755);
    assert_eq!(mode(r.file("dashboard")), 0o644);
    assert_eq!(
        lines(&r.file("dashboard")).last().unwrap()["msg"],
        "last words"
    );
}

// @spec DSRV-PROC-001, CFG-LOG-014
#[test]
fn a_log_file_deleted_or_replaced_by_hand_is_reopened_at_the_next_entry() {
    let r = rig(json!({}));
    let file = r.file("dashboard");
    r.sink.emit(Level::Info, &Map::new(), "one");
    fs::remove_file(&file).unwrap();
    r.sink.emit(Level::Info, &Map::new(), "two");
    let msgs = |p: &Path| {
        lines(p)
            .iter()
            .map(|l| l["msg"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(msgs(&file), ["two"]);
    let old = r.logs().join("dashboard.log.old");
    fs::rename(&file, &old).unwrap();
    fs::write(&file, "").unwrap();
    r.sink.emit(Level::Info, &Map::new(), "three");
    assert_eq!(msgs(&file), ["three"]);
    assert_eq!(msgs(&old), ["two"]);
}

// @spec DSRV-PROC-001, CFG-LOG-015, CFG-LOG-016
#[test]
fn a_file_that_would_pass_max_size_mb_rotates_through_numbered_files_and_those_past_max_files_are_deleted()
 {
    let r = rig(json!({"file": {"max_size_mb": 1, "max_files": 2}}));
    for i in 1..=5 {
        r.sink.emit(
            Level::Info,
            &fields(json!({"i": i, "big": big(600 * 1024)})),
            &format!("entry {i}"),
        );
    }
    let names = |dir: &Path| {
        let mut n: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        n.sort();
        n
    };
    assert_eq!(
        names(&r.logs()),
        ["dashboard.1.log", "dashboard.2.log", "dashboard.log"]
    );
    let at = |name: &str| {
        lines(&r.logs().join(name))
            .iter()
            .map(|l| l["i"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(at("dashboard.log"), [5]);
    assert_eq!(at("dashboard.1.log"), [4]);
    assert_eq!(at("dashboard.2.log"), [3]);
    fs::write(r.logs().join("dashboard.7.log"), "old\n").unwrap();
    r.sink
        .emit(Level::Info, &fields(json!({"big": big(600 * 1024)})), "six");
    assert_eq!(
        names(&r.logs()),
        ["dashboard.1.log", "dashboard.2.log", "dashboard.log"]
    );
}

// @spec DSRV-PROC-001, CFG-LOG-015
#[test]
fn a_retried_rotation_does_not_shift_the_older_files_a_second_time() {
    let r = rig(json!({"file": {"max_size_mb": 1, "max_files": 3}}));
    r.sink.emit(
        Level::Info,
        &fields(json!({"big": big(700 * 1024)})),
        "current",
    );
    fs::write(r.logs().join("dashboard.2.log"), "older\n").unwrap();
    r.sink.emit(
        Level::Info,
        &fields(json!({"big": big(700 * 1024)})),
        "next",
    );
    assert_eq!(
        fs::read_to_string(r.logs().join("dashboard.2.log")).unwrap(),
        "older\n"
    );
    assert_eq!(
        lines(&r.logs().join("dashboard.1.log"))[0]["msg"],
        "current"
    );
    assert_eq!(lines(&r.file("dashboard"))[0]["msg"], "next");
}

// @spec DSRV-PROC-001, CFG-LOG-015
#[test]
fn an_empty_file_is_never_rotated_so_an_entry_larger_than_the_limit_is_written_whole() {
    let r = rig(json!({"file": {"max_size_mb": 1, "max_files": 3}}));
    r.sink.emit(
        Level::Info,
        &fields(json!({"huge": big(2 * 1024 * 1024)})),
        "huge",
    );
    assert_eq!(fs::read_dir(r.logs()).unwrap().count(), 1);
    assert_eq!(
        lines(&r.file("dashboard"))[0]["huge"]
            .as_str()
            .unwrap()
            .len(),
        2 * 1024 * 1024
    );
}

// @spec DSRV-PROC-001, CFG-LOG-020
#[test]
fn a_log_directory_that_cannot_be_created_warns_once_per_failure_episode_while_the_terminal_keeps_every_entry()
 {
    let r = rig(json!({"terminal": "json"}));
    fs::write(r.logs(), "a file where the directory belongs").unwrap();
    r.sink.emit(Level::Info, &Map::new(), "one");
    r.sink.emit(Level::Info, &Map::new(), "two");
    let warnings = |r: &Rig| {
        r.out
            .text()
            .lines()
            .filter(|l| l.contains("cannot write the log file"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let w = warnings(&r);
    assert_eq!(w.len(), 1, "{}", r.out.text());
    let w: Value = serde_json::from_str(&w[0]).unwrap();
    assert_eq!(
        (w["level"].as_i64(), w["name"].as_str()),
        (Some(40), Some("dashboard"))
    );
    let msg = w["msg"].as_str().unwrap();
    assert!(
        msg.contains("dashboard.log: ") && (msg.ends_with("EEXIST") || msg.ends_with("ENOTDIR")),
        "{msg}"
    );
    assert!(r.out.text().contains("\"msg\":\"one\"") && r.out.text().contains("\"msg\":\"two\""));
    fs::remove_file(r.logs()).unwrap();
    r.sink.emit(Level::Info, &Map::new(), "three");
    assert_eq!(lines(&r.file("dashboard"))[0]["msg"], "three");
    fs::remove_dir_all(r.logs()).unwrap();
    fs::write(r.logs(), "broken again").unwrap();
    r.sink.emit(Level::Info, &Map::new(), "four");
    assert_eq!(warnings(&r).len(), 2, "a new episode warns again");
}

// @spec DSRV-PROC-001, CFG-LOG-021
#[test]
fn a_rotation_that_cannot_rename_warns_once_keeps_appending_and_retries_at_the_next_entry() {
    if unsafe { libc::geteuid() } == 0 {
        return; // root ignores directory permissions
    }
    let r = rig(json!({"terminal": "json", "file": {"max_size_mb": 1, "max_files": 3}}));
    let entry = |msg: &str| {
        r.sink
            .emit(Level::Info, &fields(json!({"big": big(700 * 1024)})), msg)
    };
    entry("first");
    fs::set_permissions(r.logs(), fs::Permissions::from_mode(0o555)).unwrap();
    entry("second");
    entry("third");
    fs::set_permissions(r.logs(), fs::Permissions::from_mode(0o755)).unwrap();
    let warnings = r
        .out
        .text()
        .lines()
        .filter(|l| l.contains("cannot rotate the log file"))
        .count();
    assert_eq!(warnings, 1);
    assert!(r.out.text().contains("EACCES"));
    let msgs = |p: &Path| {
        lines(p)
            .iter()
            .map(|l| l["msg"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(msgs(&r.file("dashboard")), ["first", "second", "third"]);
    entry("fourth");
    assert_eq!(msgs(&r.file("dashboard")), ["fourth"]);
    assert!(r.logs().join("dashboard.1.log").exists());
}

// @spec DSRV-PROC-001, CFG-LOG-022
#[test]
fn a_sink_built_without_the_file_or_with_it_disabled_writes_no_file() {
    let a = rig_with(
        json!({"file": {"enabled": true}}),
        false,
        false,
        "dashboard",
    );
    a.sink.emit(Level::Info, &Map::new(), "x");
    assert!(!a.logs().exists());
    assert!(a.out.text().contains("dashboard: x\n"));
    let b = rig(json!({"file": {"enabled": false}}));
    b.sink.emit(Level::Info, &Map::new(), "x");
    assert!(!b.logs().exists());
}

// @spec DSRV-PROC-001
#[test]
fn the_log_file_type_rotates_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let warned = Arc::new(Mutex::new(Vec::<String>::new()));
    let w = warned.clone();
    let mut f = LogFile::new(
        dir.path().join("logs"),
        "svc",
        100,
        1,
        Box::new(move |m| w.lock().unwrap().push(m.to_string())),
    );
    f.write(&format!("{}\n", "a".repeat(60)));
    f.write(&format!("{}\n", "b".repeat(60)));
    f.write(&format!("{}\n", "c".repeat(60)));
    assert!(warned.lock().unwrap().is_empty());
    let mut names: Vec<String> = fs::read_dir(dir.path().join("logs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["svc.1.log", "svc.log"]);
    assert!(
        fs::read_to_string(dir.path().join("logs/svc.log"))
            .unwrap()
            .starts_with('c')
    );
}

// @spec DSRV-PROC-001, CFG-LOG-013
#[test]
fn tracing_events_become_entries_with_their_fields_and_levels_and_a_fatal_event_is_level_60() {
    let r = rig(json!({"level": "trace", "terminal": "json"}));
    tracing::dispatcher::with_default(&r.sink.dispatch(), || {
        tracing::info!(
            url = "http://127.0.0.1:3000",
            lanPort = 3001u64,
            "dashboard online"
        );
        tracing::warn!(ok = true, ratio = 1.5, "warned");
        tracing::error!(path = "(unparsable)", "request failed");
        cohost_dashboard::fatal!(err = %"boom", "cannot listen");
        tracing::debug!("dbg");
        tracing::trace!("trc");
    });
    let got = r.out.text();
    let want = [
        r#"{"level":30,"time":1764079402517,"pid":1,"hostname":"h","name":"dashboard","url":"http://127.0.0.1:3000","lanPort":3001,"msg":"dashboard online"}"#,
        r#"{"level":40,"time":1764079402517,"pid":1,"hostname":"h","name":"dashboard","ok":true,"ratio":1.5,"msg":"warned"}"#,
        r#"{"level":50,"time":1764079402517,"pid":1,"hostname":"h","name":"dashboard","path":"(unparsable)","msg":"request failed"}"#,
        r#"{"level":60,"time":1764079402517,"pid":1,"hostname":"h","name":"dashboard","err":"boom","msg":"cannot listen"}"#,
        r#"{"level":20,"time":1764079402517,"pid":1,"hostname":"h","name":"dashboard","msg":"dbg"}"#,
        r#"{"level":10,"time":1764079402517,"pid":1,"hostname":"h","name":"dashboard","msg":"trc"}"#,
    ];
    assert_eq!(got, format!("{}\n", want.join("\n")));
}

// @spec DSRV-PROC-001, CFG-LOG-004
#[test]
fn an_event_below_the_level_is_written_nowhere_and_silent_writes_nothing() {
    let r = rig(json!({"level": "warn", "terminal": "json"}));
    tracing::dispatcher::with_default(&r.sink.dispatch(), || {
        tracing::info!("no");
        tracing::warn!("yes");
    });
    assert_eq!(r.out.text().lines().count(), 1);
    let s = rig(json!({"level": "silent", "terminal": "json"}));
    tracing::dispatcher::with_default(&s.sink.dispatch(), || {
        cohost_dashboard::fatal!("not even this");
    });
    assert_eq!(s.out.text(), "");
}

// @spec DSRV-PROC-001, CFG-LOG-023
#[test]
fn a_panic_is_logged_at_fatal_with_its_message_and_location_in_both_outputs() {
    let r = rig(json!({"terminal": "json"}));
    r.sink.log_panic("it broke", Some("src/x.rs:1:2"));
    let line: Value = serde_json::from_str(r.out.text().trim_end()).unwrap();
    assert_eq!(
        (line["level"].as_i64(), line["msg"].as_str()),
        (Some(60), Some("uncaught exception"))
    );
    assert_eq!(line["err"]["message"], "it broke");
    assert!(
        line["err"]["stack"]
            .as_str()
            .unwrap()
            .contains("src/x.rs:1:2")
    );
    assert_eq!(lines(&r.file("dashboard"))[0], line);
}

// @spec DSRV-START-021
#[test]
fn the_sink_answers_sometimes_to_a_call_site_its_level_disables_so_nothing_is_cached_as_never() {
    use tracing::span::{Attributes, Id, Record};
    use tracing::subscriber::Interest;
    use tracing::{Event, Metadata, Subscriber};
    type Seen = Arc<Mutex<Option<&'static Metadata<'static>>>>;
    // A subscriber that keeps the metadata of the call site it is asked about.
    struct Spy(Seen);
    impl Subscriber for Spy {
        fn register_callsite(&self, m: &'static Metadata<'static>) -> Interest {
            *self.0.lock().unwrap() = Some(m);
            Interest::sometimes()
        }
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, _: &Event<'_>) {}
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }
    let seen: Seen = Arc::default();
    tracing::subscriber::with_default(Spy(seen.clone()), || tracing::info!("a call site"));
    let meta = seen.lock().unwrap().expect("the call site registered");
    // The sink's level is `error`: the call site is `info`, so the sink does not write it, yet its interest is not `never`.
    let r = rig(json!({"level": "error"}));
    let interest = r.sink.subscriber().register_callsite(meta);
    assert!(interest.is_sometimes(), "{interest:?}");
}
