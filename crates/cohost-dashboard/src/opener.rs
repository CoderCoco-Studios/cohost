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

/// The name of a signal Linux defines; a number it does not name is `signal <n>`.
fn signal_name(n: i32) -> String {
    const NAMES: [&str; 31] = [
        "SIGHUP",
        "SIGINT",
        "SIGQUIT",
        "SIGILL",
        "SIGTRAP",
        "SIGABRT",
        "SIGBUS",
        "SIGFPE",
        "SIGKILL",
        "SIGUSR1",
        "SIGSEGV",
        "SIGUSR2",
        "SIGPIPE",
        "SIGALRM",
        "SIGTERM",
        "SIGSTKFLT",
        "SIGCHLD",
        "SIGCONT",
        "SIGSTOP",
        "SIGTSTP",
        "SIGTTIN",
        "SIGTTOU",
        "SIGURG",
        "SIGXCPU",
        "SIGXFSZ",
        "SIGVTALRM",
        "SIGPROF",
        "SIGWINCH",
        "SIGIO",
        "SIGPWR",
        "SIGSYS",
    ];
    usize::try_from(n)
        .ok()
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| NAMES.get(i))
        .map_or_else(|| format!("signal {n}"), |name| (*name).to_string())
}

/// The name of a Linux errno, as Node's error `code` spells it; `None` for a number Linux does not define.
fn errno_name(n: i32) -> Option<&'static str> {
    const NAMES: [&str; 133] = [
        "EPERM",
        "ENOENT",
        "ESRCH",
        "EINTR",
        "EIO",
        "ENXIO",
        "E2BIG",
        "ENOEXEC",
        "EBADF",
        "ECHILD",
        "EAGAIN",
        "ENOMEM",
        "EACCES",
        "EFAULT",
        "ENOTBLK",
        "EBUSY",
        "EEXIST",
        "EXDEV",
        "ENODEV",
        "ENOTDIR",
        "EISDIR",
        "EINVAL",
        "ENFILE",
        "EMFILE",
        "ENOTTY",
        "ETXTBSY",
        "EFBIG",
        "ENOSPC",
        "ESPIPE",
        "EROFS",
        "EMLINK",
        "EPIPE",
        "EDOM",
        "ERANGE",
        "EDEADLK",
        "ENAMETOOLONG",
        "ENOLCK",
        "ENOSYS",
        "ENOTEMPTY",
        "ELOOP",
        "EWOULDBLOCK",
        "ENOMSG",
        "EIDRM",
        "ECHRNG",
        "EL2NSYNC",
        "EL3HLT",
        "EL3RST",
        "ELNRNG",
        "EUNATCH",
        "ENOCSI",
        "EL2HLT",
        "EBADE",
        "EBADR",
        "EXFULL",
        "ENOANO",
        "EBADRQC",
        "EBADSLT",
        "EDEADLOCK",
        "EBFONT",
        "ENOSTR",
        "ENODATA",
        "ETIME",
        "ENOSR",
        "ENONET",
        "ENOPKG",
        "EREMOTE",
        "ENOLINK",
        "EADV",
        "ESRMNT",
        "ECOMM",
        "EPROTO",
        "EMULTIHOP",
        "EDOTDOT",
        "EBADMSG",
        "EOVERFLOW",
        "ENOTUNIQ",
        "EBADFD",
        "EREMCHG",
        "ELIBACC",
        "ELIBBAD",
        "ELIBSCN",
        "ELIBMAX",
        "ELIBEXEC",
        "EILSEQ",
        "ERESTART",
        "ESTRPIPE",
        "EUSERS",
        "ENOTSOCK",
        "EDESTADDRREQ",
        "EMSGSIZE",
        "EPROTOTYPE",
        "ENOPROTOOPT",
        "EPROTONOSUPPORT",
        "ESOCKTNOSUPPORT",
        "EOPNOTSUPP",
        "EPFNOSUPPORT",
        "EAFNOSUPPORT",
        "EADDRINUSE",
        "EADDRNOTAVAIL",
        "ENETDOWN",
        "ENETUNREACH",
        "ENETRESET",
        "ECONNABORTED",
        "ECONNRESET",
        "ENOBUFS",
        "EISCONN",
        "ENOTCONN",
        "ESHUTDOWN",
        "ETOOMANYREFS",
        "ETIMEDOUT",
        "ECONNREFUSED",
        "EHOSTDOWN",
        "EHOSTUNREACH",
        "EALREADY",
        "EINPROGRESS",
        "ESTALE",
        "EUCLEAN",
        "ENOTNAM",
        "ENAVAIL",
        "EISNAM",
        "EREMOTEIO",
        "EDQUOT",
        "ENOMEDIUM",
        "EMEDIUMTYPE",
        "ECANCELED",
        "ENOKEY",
        "EKEYEXPIRED",
        "EKEYREVOKED",
        "EKEYREJECTED",
        "EOWNERDEAD",
        "ENOTRECOVERABLE",
        "ERFKILL",
        "EHWPOISON",
    ];
    usize::try_from(n)
        .ok()
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| NAMES.get(i))
        .copied()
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
            e.raw_os_error()
                .and_then(errno_name)
                .unwrap_or("error")
                .to_string(),
        ),
    }
}

/// Starts the opener program: `spawn_opener`, or a test's.
pub type SpawnFn = std::sync::Arc<dyn Fn(&str, &[String]) -> SpawnOutcome + Send + Sync>;

/// Whether the decision to start an opener has been taken: `Ok`, or the reason it is refused.
pub type OpenGate = std::sync::Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// `Err` with the reason unless a browser opener may be started: only a process that `main` of the binary armed starts one, and in a test run
/// only when the `PATH` the opener would be found on lies under a temporary directory that vouches for it, as the Docker programs' does
/// (`refuse_outside_temp`). A pure function of its inputs (DSRV-LOC-012, DSRV-LOC-013).
// @spec DSRV-LOC-012, DSRV-LOC-013
pub fn open_refusal(
    armed: bool,
    test_run: bool,
    path: Option<&str>,
    temp: &std::path::Path,
    around: &crate::locations::Surroundings,
) -> Result<(), String> {
    if !armed {
        return Err(
            "the process is not armed, so it never starts a browser opener: only the binary's main arms it".into(),
        );
    }
    crate::stack::refuse_outside_temp(path, temp, test_run, around)
        .map_err(|why| format!("COHOST_TEST_ENV is set: {why}"))
}

/// The decision of this process, from what it is and where it stands.
pub fn process_open_gate() -> Result<(), String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let armed = crate::locations::armed();
    let test_run = crate::locations::test_run_of(armed, std::env::var_os("COHOST_TEST_ENV"), &exe);
    let path = std::env::var("PATH").ok();
    open_refusal(
        armed,
        test_run,
        path.as_deref(),
        &std::env::temp_dir(),
        &crate::locations::Surroundings::of_process(),
    )
}

/// An opener over `spawn` that asks `gate` first: a refusal starts nothing and is one warning that names the reason and never the link,
/// which carries a one-time nonce. Allowed, the program runs on a thread of its own, so the server never waits on it.
// @spec DSRV-LOC-012, DSRV-LOC-013, DASH-SHELL-UNL-014, DASH-SHELL-UNL-015
pub fn open_through(spawn: SpawnFn, gate: OpenGate) -> crate::server::Open {
    std::sync::Arc::new(move |url: &str, warn| {
        if let Err(why) = gate() {
            warn(&format!(
                "--open: the browser was not opened ({why}); {FALLBACK}"
            ));
            return;
        }
        let url = url.to_string();
        let spawn = spawn.clone();
        std::thread::spawn(move || {
            open_in_browser(&url, &ThisHost, &*spawn, &|m| warn(m));
        });
    })
}

/// The opener the binary hands the library for `--open`: the platform's, subject to the arm and the rules of a test run.
pub fn platform_open() -> crate::server::Open {
    open_through(
        std::sync::Arc::new(spawn_opener),
        std::sync::Arc::new(process_open_gate),
    )
}
