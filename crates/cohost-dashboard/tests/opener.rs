//! `--open`: the platform's opener, once, and one warning that never names the link. Ported from
//! `services/dashboard/test/opener.test.ts` (DASH-SHELL-UNL-014, DASH-SHELL-UNL-015).
use cohost_dashboard::locations::Surroundings;
use cohost_dashboard::opener::{
    Opener, OpenerHost, SpawnOutcome, open_in_browser, open_refusal, open_through, opener_for,
    spawn_opener,
};
use std::cell::RefCell;

const URL: &str = "http://127.0.0.1:3000/unlock?n=SECRETNONCE";

struct Fake {
    platform: &'static str,
    release: &'static str,
    on_path: &'static [&'static str],
}

impl OpenerHost for Fake {
    fn platform(&self) -> String {
        self.platform.into()
    }
    fn os_release(&self) -> String {
        self.release.into()
    }
    fn on_path(&self, cmd: &str) -> bool {
        self.on_path.contains(&cmd)
    }
}

fn host(platform: &'static str, release: &'static str, on_path: &'static [&'static str]) -> Fake {
    Fake {
        platform,
        release,
        on_path,
    }
}

fn opener(cmd: &str, args: &[&str]) -> Option<Opener> {
    Some(Opener {
        cmd: cmd.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
    })
}

// @spec DASH-SHELL-UNL-014
#[test]
fn the_opener_is_wslview_under_wsl_when_on_path_else_cmd_exe_start_xdg_open_on_other_linux_and_open_on_macos()
 {
    let wsl = "6.18.33.1-microsoft-standard-WSL2";
    assert_eq!(
        opener_for(&host("linux", wsl, &["wslview"])),
        opener("wslview", &[])
    );
    assert_eq!(
        opener_for(&host("linux", wsl, &[])),
        opener("cmd.exe", &["/c", "start", ""])
    );
    assert_eq!(
        opener_for(&host("linux", "4.4.0-19041-Microsoft", &[])),
        opener("cmd.exe", &["/c", "start", ""]),
        "WSL 1 names it with a capital"
    );
    assert_eq!(
        opener_for(&host("linux", "6.8.0-45-generic", &["wslview"])),
        opener("xdg-open", &[])
    );
    assert_eq!(
        opener_for(&host("macos", "24.1.0", &[])),
        opener("open", &[])
    );
    assert_eq!(opener_for(&host("windows", "10.0", &[])), None);
    assert_eq!(opener_for(&host("freebsd", "14.0", &[])), None);
}

// @spec DASH-SHELL-UNL-014
#[test]
fn the_url_is_passed_to_the_opener_once_as_its_last_argument() {
    let calls: RefCell<Vec<(String, Vec<String>)>> = RefCell::default();
    let warnings: RefCell<Vec<String>> = RefCell::default();
    open_in_browser(
        URL,
        &host("linux", "6.18.33.1-microsoft-standard-WSL2", &[]),
        &|cmd, args| {
            calls.borrow_mut().push((cmd.into(), args.to_vec()));
            SpawnOutcome::Exited {
                code: Some(0),
                signal: None,
            }
        },
        &|m| warnings.borrow_mut().push(m.into()),
    );
    assert_eq!(
        calls.into_inner(),
        vec![(
            "cmd.exe".to_string(),
            vec!["/c".into(), "start".into(), "".into(), URL.into()]
        )]
    );
    assert!(warnings.into_inner().is_empty());
}

// @spec DASH-SHELL-UNL-015
#[test]
fn an_opener_that_cannot_be_started_or_exits_non_zero_is_one_warning_naming_the_opener_and_not_the_url()
 {
    for outcome in [
        SpawnOutcome::Error("ENOENT".into()),
        SpawnOutcome::Exited {
            code: Some(3),
            signal: None,
        },
        SpawnOutcome::Exited {
            code: None,
            signal: Some("SIGKILL".into()),
        },
        SpawnOutcome::Exited {
            code: None,
            signal: None,
        },
    ] {
        let warnings: RefCell<Vec<String>> = RefCell::default();
        open_in_browser(
            URL,
            &host("linux", "6.8.0-generic", &[]),
            &|_, _| outcome.clone(),
            &|m| warnings.borrow_mut().push(m.into()),
        );
        let w = warnings.into_inner();
        assert_eq!(w.len(), 1, "{outcome:?}");
        assert!(w[0].contains("xdg-open"), "{}", w[0]);
        assert!(
            w[0].contains("open the unlock link printed in this terminal"),
            "{}",
            w[0]
        );
        assert!(
            !w[0].contains("SECRETNONCE") && !w[0].contains("/unlock"),
            "never the link: {}",
            w[0]
        );
    }
}

// @spec DASH-SHELL-UNL-015
#[test]
fn the_warning_says_how_the_opener_failed() {
    let one = |outcome: SpawnOutcome| {
        let warnings: RefCell<Vec<String>> = RefCell::default();
        open_in_browser(
            URL,
            &host("linux", "6.8.0-generic", &[]),
            &|_, _| outcome.clone(),
            &|m| warnings.borrow_mut().push(m.into()),
        );
        warnings.into_inner().remove(0)
    };
    assert_eq!(
        one(SpawnOutcome::Error("ENOENT".into())),
        "--open: the browser opener xdg-open could not be started (ENOENT); open the unlock link printed in this terminal"
    );
    assert_eq!(
        one(SpawnOutcome::Exited {
            code: Some(3),
            signal: None
        }),
        "--open: the browser opener xdg-open exited with status 3; open the unlock link printed in this terminal"
    );
    assert_eq!(
        one(SpawnOutcome::Exited {
            code: None,
            signal: Some("SIGKILL".into())
        }),
        "--open: the browser opener xdg-open ended on SIGKILL; open the unlock link printed in this terminal"
    );
    assert_eq!(
        one(SpawnOutcome::Exited {
            code: None,
            signal: None
        }),
        "--open: the browser opener xdg-open ended on a signal; open the unlock link printed in this terminal"
    );
}

// @spec DASH-SHELL-UNL-015
#[test]
fn a_platform_with_no_opener_is_one_warning_and_nothing_is_spawned() {
    let warnings: RefCell<Vec<String>> = RefCell::default();
    let spawned = RefCell::new(0);
    open_in_browser(
        URL,
        &host("windows", "10.0", &[]),
        &|_, _| {
            *spawned.borrow_mut() += 1;
            SpawnOutcome::Exited {
                code: Some(0),
                signal: None,
            }
        },
        &|m| warnings.borrow_mut().push(m.into()),
    );
    assert_eq!(*spawned.borrow(), 0);
    let w = warnings.into_inner();
    assert_eq!(w.len(), 1);
    assert!(
        w[0].contains("no browser opener is known for this platform (windows)"),
        "{}",
        w[0]
    );
    assert!(!w[0].contains("SECRETNONCE"));
}

/// An inert opener under `dir`: a shell script whose body is `body` and which runs no program but the shell's own builtins.
fn fake_opener(dir: &std::path::Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path.display().to_string()
}

// @spec DASH-SHELL-UNL-014, DASH-SHELL-UNL-015
#[test]
fn the_opener_runs_in_its_own_process_group_so_ctrl_c_on_the_dashboard_does_not_reach_it_and_its_exit_is_reported()
 {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("stat");
    // The script reads its own /proc stat with builtins: it is the opener process, and it leads its group when it was started in a new one.
    let record = fake_opener(
        dir.path(),
        "record",
        "read line < /proc/$$/stat\nprintf '%s\\n' \"$line\" > \"$1\"",
    );
    let r = spawn_opener(&record, &[out.display().to_string()]);
    assert_eq!(
        r,
        SpawnOutcome::Exited {
            code: Some(0),
            signal: None
        }
    );
    let stat = std::fs::read_to_string(&out).unwrap();
    let after_name = stat.rsplit_once(')').unwrap().1;
    let f: Vec<&str> = after_name.split_whitespace().collect();
    let (pid, ppid, pgrp) = (stat.split_whitespace().next().unwrap(), f[1], f[2]);
    assert_eq!(pgrp, pid, "the opener leads a group of its own: {stat}");
    assert_eq!(ppid, std::process::id().to_string());
    assert_ne!(pgrp, std::process::id().to_string());

    let exit4 = fake_opener(dir.path(), "exit4", "exit 4");
    assert_eq!(
        spawn_opener(&exit4, &[]),
        SpawnOutcome::Exited {
            code: Some(4),
            signal: None
        }
    );
    let kill = fake_opener(dir.path(), "kill", "kill -KILL $$");
    assert_eq!(
        spawn_opener(&kill, &[]),
        SpawnOutcome::Exited {
            code: None,
            signal: Some("SIGKILL".into())
        }
    );
    assert_eq!(
        spawn_opener("/nonexistent/cohost-opener", &[URL.into()]),
        SpawnOutcome::Error("ENOENT".into())
    );
    // Any other failure names its errno, and any signal Linux defines its name.
    assert_eq!(
        spawn_opener("/etc/passwd/cohost-opener", &[URL.into()]),
        SpawnOutcome::Error("ENOTDIR".into())
    );
    for (name, number) in [
        ("USR1", "SIGUSR1"),
        ("BUS", "SIGBUS"),
        ("TERM", "SIGTERM"),
        ("SYS", "SIGSYS"),
    ] {
        let script = fake_opener(dir.path(), name, &format!("kill -{name} $$"));
        assert_eq!(
            spawn_opener(&script, &[]),
            SpawnOutcome::Exited {
                code: None,
                signal: Some(number.into())
            }
        );
    }
}

/// A temporary directory (canonical) holding a `bin` directory with the named files.
fn bin_with(names: &[&str]) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let temp = std::fs::canonicalize(t.path()).unwrap();
    let bin = temp.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for n in names {
        std::fs::write(bin.join(n), "").unwrap();
    }
    (t, temp, bin)
}

// @spec DSRV-LOC-012, DSRV-LOC-013
#[test]
fn an_opener_is_started_only_by_an_armed_process_and_in_a_test_run_only_on_a_path_under_the_temporary_directory()
 {
    let (_t, temp, bin) = bin_with(&["xdg-open"]);
    let path = bin.to_str().unwrap();
    let none = Surroundings::default();
    let why = open_refusal(false, false, Some(path), &temp, &none).unwrap_err();
    assert!(why.contains("not armed"), "{why}");
    let why = open_refusal(false, true, Some(path), &temp, &none).unwrap_err();
    assert!(why.contains("not armed"), "{why}");
    // Armed, in a test run: a PATH under the temporary directory passes, any other entry or a missing PATH is refused.
    assert_eq!(open_refusal(true, true, Some(path), &temp, &none), Ok(()));
    assert!(open_refusal(true, true, Some("/usr/bin"), &temp, &none).is_err());
    assert!(open_refusal(true, true, Some(&format!("{path}:/usr/bin")), &temp, &none).is_err());
    assert!(open_refusal(true, true, None, &temp, &none).is_err());
    // Armed outside a test run nothing is judged: the owner's own opener runs.
    assert_eq!(
        open_refusal(true, false, Some("/usr/bin"), &temp, &none),
        Ok(())
    );
}

// @spec DSRV-LOC-013
#[test]
fn an_opener_name_that_links_out_of_the_temporary_directory_is_refused_in_a_test_run() {
    let (_t, temp, bin) = bin_with(&[]);
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("real"), "").unwrap();
    for name in ["wslview", "cmd.exe", "xdg-open", "open"] {
        let link = bin.join(name);
        std::os::unix::fs::symlink(outside.path().join("real"), &link).unwrap();
        // The outside directory is a temporary directory too, so the link is judged against this one alone.
        let why = open_refusal(
            true,
            true,
            Some(bin.to_str().unwrap()),
            &temp,
            &Surroundings::default(),
        );
        let target = std::fs::canonicalize(outside.path()).unwrap();
        if target.starts_with(&temp) {
            continue;
        }
        let why = why.expect_err(name);
        assert!(why.contains(name), "{why}");
        std::fs::remove_file(&link).unwrap();
    }
}

// @spec DSRV-LOC-012
#[test]
fn a_refused_opener_spawns_nothing_and_warns_once_without_the_link_and_an_allowed_one_spawns_with_it()
 {
    use std::sync::{Arc, Mutex, mpsc};
    let warned: Arc<Mutex<Vec<String>>> = Arc::default();
    let w = warned.clone();
    let warn: cohost_dashboard::server::Warn =
        Arc::new(move |m: &str| w.lock().unwrap().push(m.to_string()));
    let (tx, rx) = mpsc::channel::<(String, Vec<String>)>();
    let tx = Mutex::new(tx);
    let spawn: cohost_dashboard::opener::SpawnFn = Arc::new(move |cmd: &str, args: &[String]| {
        tx.lock()
            .unwrap()
            .send((cmd.to_string(), args.to_vec()))
            .unwrap();
        SpawnOutcome::Exited {
            code: Some(0),
            signal: None,
        }
    });
    let refused = open_through(spawn.clone(), Arc::new(|| Err("because".into())));
    refused(URL, warn.clone());
    assert!(rx.try_recv().is_err(), "nothing was spawned");
    {
        let w = warned.lock().unwrap();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].starts_with("--open:") && w[0].contains("because"),
            "{}",
            w[0]
        );
        assert!(
            !w[0].contains("SECRETNONCE") && !w[0].contains("http"),
            "{}",
            w[0]
        );
    }
    let allowed = open_through(spawn, Arc::new(|| Ok(())));
    allowed(URL, warn);
    let (_cmd, args) = rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the opener thread spawned");
    assert_eq!(args.last().map(String::as_str), Some(URL));
}
