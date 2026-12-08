//! `--open`: the platform's opener, once, and one warning that never names the link. Ported from
//! `services/dashboard/test/opener.test.ts` (DASH-SHELL-UNL-014, DASH-SHELL-UNL-015).
use cohost_dashboard::opener::{
    Opener, OpenerHost, SpawnOutcome, open_in_browser, opener_for, spawn_opener,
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

// @spec DASH-SHELL-UNL-014, DASH-SHELL-UNL-015
#[test]
fn the_opener_runs_in_its_own_process_group_so_ctrl_c_on_the_dashboard_does_not_reach_it_and_its_exit_is_reported()
 {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("stat");
    // `cat` reads its own /proc stat: its parent is the shell, and the shell leads its group when it was started in a new one.
    let script = r#"cat /proc/self/stat > "$1"; :"#;
    let r = spawn_opener(
        "sh",
        &[
            "-c".into(),
            script.into(),
            "sh".into(),
            out.display().to_string(),
        ],
    );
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
    let (ppid, pgrp) = (f[1], f[2]);
    assert_eq!(
        pgrp, ppid,
        "the shell the opener started leads a group of its own: {stat}"
    );
    assert_ne!(pgrp, std::process::id().to_string());

    assert_eq!(
        spawn_opener("sh", &["-c".into(), "exit 4".into()]),
        SpawnOutcome::Exited {
            code: Some(4),
            signal: None
        }
    );
    assert_eq!(
        spawn_opener("sh", &["-c".into(), "kill -KILL $$".into()]),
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
        assert_eq!(
            spawn_opener("sh", &["-c".into(), format!("kill -{name} $$")]),
            SpawnOutcome::Exited {
                code: None,
                signal: Some(number.into())
            }
        );
    }
}
