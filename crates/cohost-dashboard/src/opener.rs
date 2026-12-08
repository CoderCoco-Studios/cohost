//! `--open` (DASH-SHELL-UNL-014, DASH-SHELL-UNL-015): hands the start unlock link to the platform's opener, so the owner's browser opens
//! already unlocked. A failure is one warning that names the opener and never the link, which carries a one-time nonce.
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Stdio};

/// What choosing an opener reads of the machine.
pub trait OpenerHost {
    /// The platform as `std::env::consts::OS` names it.
    fn platform(&self) -> String;
    /// The kernel release (`/proc/sys/kernel/osrelease`); it names `microsoft` under WSL.
    fn os_release(&self) -> String;
    /// True when `cmd` is an executable on `PATH`.
    fn on_path(&self, cmd: &str) -> bool;
}

/// This machine.
pub struct ThisHost;

impl OpenerHost for ThisHost {
    fn platform(&self) -> String {
        std::env::consts::OS.to_string()
    }

    fn os_release(&self) -> String {
        std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default()
    }

    fn on_path(&self, cmd: &str) -> bool {
        let Some(path) = std::env::var_os("PATH") else {
            return false;
        };
        std::env::split_paths(&path).any(|dir| {
            if dir.as_os_str().is_empty() {
                return false;
            }
            CString::new(dir.join(cmd).as_os_str().as_bytes())
                // SAFETY: `access` reads a NUL-terminated path that lives for the call.
                .is_ok_and(|p| unsafe { libc::access(p.as_ptr(), libc::X_OK) } == 0)
        })
    }
}

/// The opener for a platform and the arguments that go before the URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opener {
    pub cmd: String,
    pub args: Vec<String>,
}

/// How a spawned opener ended: not started (`Error`, with the error's code), or its exit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnOutcome {
    Error(String),
    Exited {
        code: Option<i32>,
        signal: Option<String>,
    },
}

fn opener(cmd: &str, args: &[&str]) -> Option<Opener> {
    Some(Opener {
        cmd: cmd.to_string(),
        args: args.iter().map(|a| a.to_string()).collect(),
    })
}

/// The opener for this machine, or `None` when the platform has none.
// @spec DASH-SHELL-UNL-014
pub fn opener_for(host: &dyn OpenerHost) -> Option<Opener> {
    match host.platform().as_str() {
        "macos" => opener("open", &[]),
        "linux" if host.os_release().to_lowercase().contains("microsoft") => {
            if host.on_path("wslview") {
                opener("wslview", &[])
            } else {
                opener("cmd.exe", &["/c", "start", ""])
            }
        }
        "linux" => opener("xdg-open", &[]),
        _ => None,
    }
}

const FALLBACK: &str = "open the unlock link printed in this terminal";

/// Opens `url` once with the platform's opener; one warning, naming the opener and not the URL, when that fails.
// @spec DASH-SHELL-UNL-014, DASH-SHELL-UNL-015
pub fn open_in_browser(
    url: &str,
    host: &dyn OpenerHost,
    spawn: &dyn Fn(&str, &[String]) -> SpawnOutcome,
    warn: &dyn Fn(&str),
) {
    let Some(opener) = opener_for(host) else {
        warn(&format!(
            "--open: no browser opener is known for this platform ({}); {FALLBACK}",
            host.platform()
        ));
        return;
    };
    let mut args = opener.args.clone();
    args.push(url.to_string());
    let why = match spawn(&opener.cmd, &args) {
        SpawnOutcome::Error(code) => Some(format!("could not be started ({code})")),
        SpawnOutcome::Exited { code: Some(0), .. } => None,
        SpawnOutcome::Exited { code: Some(n), .. } => Some(format!("exited with status {n}")),
        SpawnOutcome::Exited { code: None, signal } => Some(format!(
            "ended on {}",
            signal.unwrap_or_else(|| "a signal".into())
        )),
    };
    if let Some(why) = why {
        warn(&format!(
            "--open: the browser opener {} {why}; {FALLBACK}",
            opener.cmd
        ));
    }
}

fn signal_name(n: i32) -> String {
    match n {
        1 => "SIGHUP".into(),
        2 => "SIGINT".into(),
        3 => "SIGQUIT".into(),
        6 => "SIGABRT".into(),
        9 => "SIGKILL".into(),
        11 => "SIGSEGV".into(),
        13 => "SIGPIPE".into(),
        14 => "SIGALRM".into(),
        15 => "SIGTERM".into(),
        other => format!("signal {other}"),
    }
}

/// Runs the opener in its own process group, its output discarded, and waits for it to end or fail to start, so Ctrl+C in the
/// dashboard's terminal does not reach a browser the opener started in the foreground.
// @spec DASH-SHELL-UNL-015
pub fn spawn_opener(cmd: &str, args: &[String]) -> SpawnOutcome {
    let started = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    match started.and_then(|mut child| child.wait()) {
        Ok(status) => SpawnOutcome::Exited {
            code: status.code(),
            signal: status.signal().map(signal_name),
        },
        Err(e) => SpawnOutcome::Error(
            match e.kind() {
                std::io::ErrorKind::NotFound => "ENOENT",
                std::io::ErrorKind::PermissionDenied => "EACCES",
                _ => "error",
            }
            .to_string(),
        ),
    }
}

/// The opener the binary hands the library for `--open`: the platform's, run on a thread of its own so the server never waits on it.
pub fn platform_open() -> crate::server::Open {
    std::sync::Arc::new(|url: &str, warn| {
        let url = url.to_string();
        std::thread::spawn(move || {
            open_in_browser(&url, &ThisHost, &spawn_opener, &|m| warn(m));
        });
    })
}
