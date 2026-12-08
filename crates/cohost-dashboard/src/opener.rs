//! `--open` (DASH-SHELL-UNL-014, DASH-SHELL-UNL-015): hands the start unlock link to the platform's opener, so the owner's browser opens
//! already unlocked. A failure is one warning that names the opener and never the link, which carries a one-time nonce.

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
        todo!()
    }
    fn os_release(&self) -> String {
        todo!()
    }
    fn on_path(&self, _cmd: &str) -> bool {
        todo!()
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

/// The opener for this machine, or `None` when the platform has none.
// @spec DASH-SHELL-UNL-014
pub fn opener_for(_host: &dyn OpenerHost) -> Option<Opener> {
    todo!()
}

/// Opens `url` once with the platform's opener; one warning, naming the opener and not the URL, when that fails.
// @spec DASH-SHELL-UNL-014, DASH-SHELL-UNL-015
pub fn open_in_browser(
    _url: &str,
    _host: &dyn OpenerHost,
    _spawn: &dyn Fn(&str, &[String]) -> SpawnOutcome,
    _warn: &dyn Fn(&str),
) {
    todo!()
}

/// Runs the opener in its own process group, its output discarded, and waits for it to end or fail to start.
// @spec DASH-SHELL-UNL-015
pub fn spawn_opener(_cmd: &str, _args: &[String]) -> SpawnOutcome {
    todo!()
}

/// The opener the binary hands the library for `--open`: the platform's, run on a thread of its own so the server never waits on it.
pub fn platform_open() -> crate::server::Open {
    todo!()
}
