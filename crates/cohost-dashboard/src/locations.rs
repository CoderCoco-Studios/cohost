//! The locations the start path resolves (DSRV-LOC-001 to -020), and the rules that keep a test run off the developer's own: the process
//! is armed only by `main` of the binary, so every other process is a test run, in which no default is resolved, every location is named
//! and every one lies under a system temporary directory that is not too broad. Each rule is a function over its inputs, so it is tested
//! without a process, a store or a path outside a temporary directory.
use crate::stack::is_test_harness;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Where the app's read-only resources are: beside an installed executable, or in a checkout (DSRV-LOC-003, DSRV-LOC-024).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    /// An installed app: the resources folder found from the executable (DSRV-LOC-023), and the directory the executable is in.
    Installed {
        resources: PathBuf,
        bin_dir: PathBuf,
    },
    /// A checkout the caller names, `COHOST_APP_ROOT` for the app (DESK-PROC-022), or the temporary root of a test run.
    Checkout { root: PathBuf },
}

/// The desktop audio helper's file name, beside an installed executable.
pub const HELPER_NAME: &str = "cohost-desktop-audio";

impl Layout {
    fn under(&self, installed: &str, checkout: &str) -> PathBuf {
        match self {
            Layout::Installed { resources, .. } => resources.join(installed),
            Layout::Checkout { root } => root.join(checkout),
        }
    }
    /// The built UI.
    pub fn ui_dir(&self) -> PathBuf {
        self.under("ui", "services/dashboard/dist-ui")
    }
    /// The built docs site.
    pub fn docs_dir(&self) -> PathBuf {
        self.under("docs", "docs/.vitepress/dist")
    }
    /// The examples a new settings store is seeded from.
    pub fn seed_dir(&self) -> PathBuf {
        self.under("seed", "config")
    }
    /// The directory of the Compose files.
    pub fn compose_dir(&self) -> PathBuf {
        self.under("compose", "")
    }
    /// The directory of the container files of the engines built locally.
    pub fn docker_dir(&self) -> PathBuf {
        self.under("docker", "docker")
    }
    /// The Compose files' and container files' directories the stack is handed, with the checkout root in the checkout layout
    /// (DSRV-LOC-024; control-plane CTRL-STACK-062, CTRL-STACK-064).
    // @spec DSRV-LOC-024
    pub fn compose_files(&self) -> cohost_control::compose::ComposeFiles {
        cohost_control::compose::ComposeFiles {
            compose_dir: self.compose_dir(),
            docker_dir: self.docker_dir(),
            checkout: self.checkout().map(Path::to_path_buf),
        }
    }
    /// The desktop audio helper's program.
    pub fn helper(&self) -> PathBuf {
        match self {
            Layout::Installed { bin_dir, .. } => bin_dir.join(HELPER_NAME),
            Layout::Checkout { root } => root.join(HELPER_PROGRAM),
        }
    }
    /// The checkout root, in the checkout layout.
    pub fn checkout(&self) -> Option<&Path> {
        match self {
            Layout::Checkout { root } => Some(root),
            Layout::Installed { .. } => None,
        }
    }
}

/// The installed layout of the executable `exe` (DSRV-LOC-023): symbolic links followed, the resources folder is `../lib/cohost` from
/// the executable's directory, and it must be a directory; `Err` names the folder otherwise. The working directory plays no part.
// @spec DSRV-LOC-023, DSRV-LOC-025
pub fn installed_layout(exe: &Path) -> Result<Layout, String> {
    let exe = std::fs::canonicalize(exe).map_err(|e| {
        format!(
            "the running program {} cannot be resolved: {e}",
            exe.display()
        )
    })?;
    let bin_dir = exe
        .parent()
        .ok_or_else(|| format!("the running program {} has no directory", exe.display()))?
        .to_path_buf();
    let folder = bin_dir.join("../lib/cohost");
    let resources = std::fs::canonicalize(&folder).unwrap_or(folder);
    if !resources.is_dir() {
        return Err(format!(
            "the app's resources folder {} is not a directory: the app is not installed whole; install it again",
            resources.display()
        ));
    }
    Ok(Layout::Installed { resources, bin_dir })
}

static ARMED: AtomicBool = AtomicBool::new(false);

/// Arms the process: from now on the start path may resolve a default location and build the real Docker executor, subject to the rules
/// of a test run. Only `main` of the app's binary (`crates/cohost-desktop/src/main.rs`) calls it, once; no test, and no library code, ever does (a repository test reads the sources
/// for any other mention).
// @spec DSRV-LOC-007
#[doc(hidden)]
pub fn arm_process_defaults_binary_main_only() {
    ARMED.store(true, Ordering::SeqCst);
}

/// Whether `main` of the binary armed the process: false in every test process, whatever the build layout or the environment.
pub fn armed() -> bool {
    ARMED.load(Ordering::SeqCst)
}

/// Where the process stands, which a guard needs and which is passed in so the guard stays a pure function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Surroundings {
    /// The home directory of the user the process runs as.
    pub home: Option<PathBuf>,
    /// The process's `HOME` and `XDG_DATA_HOME`, which the per-user data folder is found from (config CFG-DIR-007).
    pub home_env: Option<String>,
    pub xdg_data_home: Option<String>,
    /// The repository checkout this program was built from.
    pub checkout: Option<PathBuf>,
    /// The directory of the default master key file (`~/.config/cohost` under the home directory of the user database).
    pub key_dir: Option<PathBuf>,
    /// The running executable, which the installed layout's resources are found from (DSRV-LOC-023).
    pub exe: Option<PathBuf>,
    /// The main checkout of the repository: the one that holds the real data directory, which differs from `checkout` when the program
    /// was built in a worktree.
    pub main_checkout: Option<PathBuf>,
}

impl Surroundings {
    /// The surroundings of this process: the home directory the system records for the user (not the `HOME` variable, which a test
    /// may set to anything), and the checkout this program was built from.
    pub fn of_process() -> Surroundings {
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let checkout = std::fs::canonicalize(checkout).ok();
        let home = home_of_user();
        Surroundings {
            key_dir: home.as_ref().map(|h| h.join(".config").join("cohost")),
            main_checkout: checkout.as_deref().and_then(main_checkout_of),
            home_env: std::env::var("HOME").ok(),
            exe: std::env::current_exe().ok(),
            xdg_data_home: std::env::var("XDG_DATA_HOME").ok(),
            home,
            checkout,
        }
    }
}

/// The main checkout of the repository that `checkout` belongs to, found by reading files alone (no `git` process): `checkout/.git` is
/// a directory in the main checkout itself, and in a worktree a file `gitdir: <worktree's git directory>`, whose `commondir` file names
/// the common git directory, which lies in the main checkout (`<main>/.git`). `None` when that cannot be resolved.
// @spec DSRV-LOC-016
pub fn main_checkout_of(checkout: &Path) -> Option<PathBuf> {
    let dot_git = checkout.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).ok()?;
    if meta.is_dir() {
        return std::fs::canonicalize(checkout).ok();
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let gitdir = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let gitdir = checkout.join(gitdir);
    let common = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let common = std::fs::canonicalize(gitdir.join(common.trim())).ok()?;
    (common.file_name()? == ".git")
        .then(|| common.parent().map(Path::to_path_buf))
        .flatten()
}

/// The home directory of the user the process runs as, from the system's user database; `HOME` only when that has no answer.
fn home_of_user() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; 16 * 1024];
    // SAFETY: `pwd` and `buf` outlive the call, `buf.len()` is its size, and `found` is read only when the call reports success.
    let home = unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut found,
        );
        (rc == 0 && !found.is_null() && !pwd.pw_dir.is_null())
            .then(|| std::ffi::CStr::from_ptr(pwd.pw_dir).to_bytes().to_vec())
    };
    match home {
        Some(h) if !h.is_empty() => Some(PathBuf::from(std::ffi::OsStr::from_bytes(&h))),
        _ => std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from),
    }
}

/// Whether the run is a test run: the process is not armed, or `is_test_run` says so (DSRV-LOC-001).
pub fn test_run_of(armed: bool, test_env: Option<OsString>, exe: &Path) -> bool {
    !armed || is_test_run(test_env, exe)
}

/// `Err` naming the first of the root, the data directory and the key file that is not named, in a test run (DSRV-LOC-006).
// @spec DSRV-LOC-006
pub fn unnamed_location(
    test_run: bool,
    root: Option<&Path>,
    data_dir: Option<&Path>,
    key_file: Option<&Path>,
) -> Result<(), &'static str> {
    if !test_run {
        return Ok(());
    }
    if root.is_none() {
        return Err("checkout root");
    }
    if data_dir.is_none() {
        return Err("data directory");
    }
    if key_file.is_none() {
        return Err("key file");
    }
    Ok(())
}

/// The locations a caller names; every one that is absent is a default outside a test run and a refusal inside one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    /// The checkout root: named, the start uses the checkout layout; absent, the installed one (DSRV-LOC-003).
    pub root: Option<PathBuf>,
    /// The settings store's data directory.
    pub data_dir: Option<PathBuf>,
    /// The settings store's master key file.
    pub key_file: Option<PathBuf>,
    /// The built UI.
    pub ui_dir: Option<PathBuf>,
    /// The built docs site.
    pub docs_dir: Option<PathBuf>,
}

/// The locations the start path works on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locations {
    /// Where the read-only resources are (DSRV-LOC-024).
    pub layout: Layout,
    pub data_dir: PathBuf,
    /// `None` is the settings store's own default key file (outside a test run only).
    pub key_file: Option<PathBuf>,
    pub ui_dir: PathBuf,
    pub docs_dir: PathBuf,
    /// Where a new settings store is seeded from (DSRV-LOC-005).
    pub seed_dir: PathBuf,
}

/// Whether the process is a test run: `COHOST_TEST_ENV` is set and not empty, or `exe`, the running program, is a Rust test harness
/// binary (DSRV-LOC-001, DSRV-STK-006).
// @spec DSRV-LOC-001
pub fn is_test_run(test_env: Option<OsString>, exe: &Path) -> bool {
    test_env.is_some_and(|v| !v.is_empty()) || is_test_harness(exe)
}

/// The locations the binary names: in a test run (`test_env` set and not empty) with `test_root` set and not empty, every one below that
/// directory; otherwise none, and `test_root` is ignored (DSRV-LOC-004, DSRV-RTE-041).
// @spec DSRV-LOC-004
pub fn given_from_env(test_env: Option<OsString>, test_root: Option<OsString>) -> Given {
    match crate::server::root_from_env(test_env, test_root) {
        None => Given::default(),
        Some(root) => Given {
            data_dir: Some(root.join("data")),
            key_file: Some(root.join("keys/master.key")),
            ui_dir: Some(root.join("services/dashboard/dist-ui")),
            docs_dir: Some(root.join("docs/.vitepress/dist")),
            root: Some(root),
        },
    }
}

/// The locations the process names, from `COHOST_TEST_ENV` and `COHOST_TEST_ROOT` (`given_from_env`); the one place the app's `main` has them read.
// @spec DSRV-LOC-004, DSRV-RTE-040, DSRV-RTE-041
pub fn given_from_process_env() -> Given {
    given_from_env(
        std::env::var_os("COHOST_TEST_ENV"),
        std::env::var_os("COHOST_TEST_ROOT"),
    )
}

/// `given` with the checkout root the caller names in `COHOST_APP_ROOT` (`app_root`): outside a test run (`test_env` unset or empty)
/// a value that is set and not empty must name an existing directory, which becomes the root (DSRV-LOC-003) in its canonical form, so
/// a relative value is read once against the launcher's directory and no location resolved later depends on it (DSRV-LOC-025); a value that does not is refused with a message naming the variable (DESK-PROC-023). A test run and an unset or
/// empty value leave `given` as it is (DESK-PROC-022).
// @spec DESK-PROC-022, DESK-PROC-023, DESK-PROC-024
pub fn given_with_app_root(
    given: Given,
    test_env: Option<OsString>,
    app_root: Option<OsString>,
) -> Result<Given, String> {
    if test_env.is_some_and(|v| !v.is_empty()) {
        return Ok(given);
    }
    let Some(root) = app_root.filter(|v| !v.is_empty()) else {
        return Ok(given);
    };
    let root = PathBuf::from(root);
    let refused = || {
        format!(
            "COHOST_APP_ROOT is {}, which is not an existing directory",
            root.display()
        )
    };
    if !root.is_dir() {
        return Err(refused());
    }
    let root = std::fs::canonicalize(&root).map_err(|_| refused())?;
    Ok(Given {
        root: Some(root),
        ..given
    })
}

/// The locations the process names: `given_from_process_env` with `COHOST_APP_ROOT` (`given_with_app_root`); the one place the app's
/// `main` has them read.
// @spec DESK-PROC-022, DESK-PROC-023
pub fn given_from_process_env_and_app_root() -> Result<Given, String> {
    given_with_app_root(
        given_from_process_env(),
        std::env::var_os("COHOST_TEST_ENV"),
        std::env::var_os("COHOST_APP_ROOT"),
    )
}

/// The UI or docs directory: the one named, or the default `default`, which in a test run is accepted only when it lies inside the
/// repository checkout `checkout`, where it is read and never written (DSRV-LOC-009).
// @spec DSRV-LOC-009
pub fn read_only_default(
    named: Option<PathBuf>,
    test_run: bool,
    what: &str,
    default: &Path,
    checkout: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(n) = named {
        return Ok(n);
    }
    if test_run && !checkout.is_some_and(|c| default.starts_with(c)) {
        return Err(format!(
            "this is a test run and the {what} was not named, and its default {} is not inside the repository checkout",
            default.display()
        ));
    }
    Ok(default.to_path_buf())
}

/// The canonical form of the system temporary directory, when it can vouch for what lies under it.
// @spec DSRV-LOC-008, DSRV-LOC-016
pub fn canonical_temp(temp: &Path, around: &Surroundings) -> Result<PathBuf, String> {
    let temp = std::fs::canonicalize(temp).map_err(|e| {
        format!(
            "the temporary directory {} cannot be resolved: {e}",
            temp.display()
        )
    })?;
    if !temp.components().any(|c| matches!(c, Component::Normal(_))) {
        return Err(format!(
            "the temporary directory {} is the root of the file system, so nothing can be shown to be inside it",
            temp.display()
        ));
    }
    // A broad temporary directory vouches for nothing: the home directory, anything above it or below it, the checkouts and the default key
    // file's directory are never under it, and it is never under them.
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if let Some(home) = around.home.as_deref().map(real)
        && (home.starts_with(&temp) || temp.starts_with(&home))
    {
        return Err(format!(
            "the temporary directory {} is the home directory, contains it or lies under it, so being under it shows nothing",
            temp.display()
        ));
    }
    for (what, p) in [
        ("the repository checkout", &around.checkout),
        ("the main checkout of the repository", &around.main_checkout),
        ("the default key file's directory", &around.key_dir),
    ] {
        if let Some(p) = p.as_deref().map(real)
            && (p.starts_with(&temp) || temp.starts_with(&p))
        {
            return Err(format!(
                "the temporary directory {} is {what}, lies in it or contains it, so being under it shows nothing",
                temp.display()
            ));
        }
    }
    Ok(temp)
}

/// The resolved form of `path`, which names something that may not exist yet, when it lies under `temp` (itself canonical): the nearest
/// ancestor that exists as an entry (a link counts, dangling or not) is canonicalised, so a link on the way is followed and a dangling one
/// is refused, and the part below it, which names nothing yet, may not climb with `..`.
fn under_temp(path: &Path, temp: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("it is not an absolute path".into());
    }
    let mut base = path;
    while std::fs::symlink_metadata(base).is_err() {
        base = base
            .parent()
            .ok_or_else(|| "it has no ancestor that exists".to_string())?;
    }
    let rest = path.strip_prefix(base).unwrap_or(Path::new(""));
    if rest.components().any(|c| c == Component::ParentDir) {
        return Err("it climbs out with `..` below the part that exists".into());
    }
    // A dangling link has no target to resolve, so it is refused here, where it would otherwise be created through.
    let real = std::fs::canonicalize(base)
        .map_err(|e| format!("{} cannot be resolved: {e}", base.display()))?;
    // A `..` inside the part that exists is resolved by `canonicalize`; the one below it was refused above.
    if real.starts_with(temp) {
        Ok(real.join(rest))
    } else {
        Err(format!(
            "it resolves to {}, which is not under the temporary directory {}",
            real.join(rest).display(),
            temp.display()
        ))
    }
}

/// `under_temp` for the other modules of the crate: the resolved form of `path` when it lies under `temp`, itself canonical.
pub(crate) fn resolved_under_temp(path: &Path, temp: &Path) -> Result<PathBuf, String> {
    under_temp(path, temp)
}

/// Where the desktop audio helper's program is, relative to the checkout root (DSRV-HLP-002): what the build tasks build.
pub const HELPER_PROGRAM: &str = "target/release/cohost-desktop-audio";

/// The desktop audio helper's program (DSRV-HLP-002): outside a test run the one named, or the helper of the layout `layout`
/// (DSRV-LOC-024); in a test run no default is resolved, and a named program is refused unless it lies under the system temporary directory
/// `temp`, as DSRV-LOC-002 states for the other locations. Whether the file exists is not judged here: a program that is not built
/// is the helper's `unavailable` state, not a refusal.
// @spec DSRV-HLP-002
pub fn helper_program(
    named: Option<&Path>,
    test_run: bool,
    layout: &Layout,
    temp: &Path,
    around: &Surroundings,
) -> Result<Option<PathBuf>, String> {
    if !test_run {
        return Ok(Some(
            named.map_or_else(|| layout.helper(), Path::to_path_buf),
        ));
    }
    let Some(named) = named else {
        return Ok(None);
    };
    let refused = |why: String| {
        format!(
            "the desktop audio helper's program {} is refused in a test run: {why}",
            named.display()
        )
    };
    let temp = canonical_temp(temp, around).map_err(refused)?;
    let resolved = under_temp(named, &temp).map_err(refused)?;
    refuse_real_default(&resolved, around).map_err(refused)?;
    Ok(Some(named.to_path_buf()))
}

/// The helper's program the binary names: in a test run (`test_env` set and not empty) with `test_root` set and not empty,
/// `HELPER_PROGRAM` below that directory, as every other location is (DSRV-LOC-004); otherwise none, and the default applies.
// @spec DSRV-HLP-002
pub fn helper_program_from_env(
    test_env: Option<OsString>,
    test_root: Option<OsString>,
) -> Option<PathBuf> {
    crate::server::root_from_env(test_env, test_root).map(|root| root.join(HELPER_PROGRAM))
}

/// `helper_program_from_env` over the process's `COHOST_TEST_ENV` and `COHOST_TEST_ROOT`; the one place the app's `main` has it read.
// @spec DSRV-HLP-002
pub fn helper_program_from_process_env() -> Option<PathBuf> {
    helper_program_from_env(
        std::env::var_os("COHOST_TEST_ENV"),
        std::env::var_os("COHOST_TEST_ROOT"),
    )
}

/// `Err` when `resolved`, a location already resolved, equals, contains or lies under a place the developer's own files are: the default
/// key file's directory, the main checkout and the checkout this program was built from (DSRV-LOC-017).
// @spec DSRV-LOC-017
pub fn refuse_real_default(resolved: &Path, around: &Surroundings) -> Result<(), String> {
    for (what, p) in [
        ("the default key file's directory", &around.key_dir),
        ("the main checkout of the repository", &around.main_checkout),
        ("the repository checkout", &around.checkout),
    ] {
        let Some(p) = p.as_deref() else { continue };
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if resolved.starts_with(&p) || p.starts_with(resolved) {
            return Err(format!(
                "it is {what} {}, lies in it or contains it",
                p.display()
            ));
        }
    }
    Ok(())
}

/// The Redis address the binary names in a test run that names none: port 1 is reserved and nothing listens on it, so no connection
/// reaches a bus.
pub const UNREACHABLE_BUS: &str = "redis://127.0.0.1:1";

/// The Redis URL the binary names for the feed: in a test run (`test_env` set and not empty) the `REDIS_URL` the caller passed, or
/// `UNREACHABLE_BUS` when it passed none, never Redis on its default port; outside one none, and the server reads `REDIS_URL` itself
/// (DSRV-LOC-015).
// @spec DSRV-LOC-015
pub fn test_run_redis_url(
    test_env: Option<OsString>,
    redis_url: Option<OsString>,
) -> Option<String> {
    test_env.filter(|v| !v.is_empty())?;
    Some(redis_url.filter(|u| !u.is_empty()).map_or_else(
        || UNREACHABLE_BUS.to_string(),
        |u| u.to_string_lossy().into_owned(),
    ))
}

/// The Redis URL the process names for the feed, from `COHOST_TEST_ENV` and `REDIS_URL` (`test_run_redis_url`).
// @spec DSRV-LOC-015
pub fn process_test_run_redis_url() -> Option<String> {
    test_run_redis_url(
        std::env::var_os("COHOST_TEST_ENV"),
        std::env::var_os("REDIS_URL"),
    )
}

/// `Err` naming the bus when a test run was given neither a bus nor a Redis URL for the feed: the server would take `REDIS_URL` or
/// Redis on its default port, a bus the developer's own stack may use (DSRV-LOC-014).
// @spec DSRV-LOC-014
pub fn unnamed_bus(test_run: bool, bus_named: bool, url_named: bool) -> Result<(), &'static str> {
    if test_run && !bus_named && !url_named {
        return Err("bus");
    }
    Ok(())
}

/// The per-user data folder outside a test run (DSRV-RTE-030): from `XDG_DATA_HOME`, else `HOME`, else the user database's home
/// directory (config CFG-DIR-007), whatever the test environment says, and never from the working directory.
fn per_user_data_dir(around: &Surroundings) -> Result<PathBuf, String> {
    let home =
        cohost_config::paths::home_dir_of(around.home_env.as_deref(), || around.home.clone());
    cohost_config::paths::data_dir_in(
        false,
        None,
        around.xdg_data_home.as_deref(),
        home.as_deref(),
        // Read only for a test environment's folder, which this is not.
        Path::new("/"),
    )
    .map_err(|e| e.message)
}

/// The locations of a start: in a test run every one named and under `temp`, in the checkout layout of the named root; outside one
/// the layout's (the checkout the caller names, else the installed app's, DSRV-LOC-003) with the per-user data folder. The refusal
/// says which location and why, and nothing has been opened, created, locked or bound. The working directory is not an input: no
/// location depends on it (DSRV-LOC-025).
// @spec DSRV-LOC-001, DSRV-LOC-002, DSRV-LOC-003, DSRV-LOC-005, DSRV-LOC-008, DSRV-LOC-016, DSRV-LOC-017, DSRV-LOC-018, DSRV-LOC-019, DSRV-LOC-020
// @spec DSRV-RTE-030, DSRV-LOC-024, DSRV-LOC-025
pub fn resolve_locations(
    given: Given,
    test_run: bool,
    temp: &Path,
    around: &Surroundings,
) -> Result<Locations, String> {
    if !test_run {
        let layout = match given.root {
            Some(root) => Layout::Checkout { root },
            None => installed_layout(around.exe.as_deref().ok_or(
                "the running program cannot be told, so the app's resources folder cannot be found",
            )?)?,
        };
        return Ok(Locations {
            data_dir: match given.data_dir {
                Some(d) => d,
                None => per_user_data_dir(around)?,
            },
            key_file: given.key_file,
            ui_dir: given.ui_dir.unwrap_or_else(|| layout.ui_dir()),
            docs_dir: given.docs_dir.unwrap_or_else(|| layout.docs_dir()),
            seed_dir: layout.seed_dir(),
            layout,
        });
    }
    let named = |what: &str, v: Option<PathBuf>| {
        v.ok_or_else(|| {
            format!(
                "this is a test run (COHOST_TEST_ENV is set or the program is a Rust test harness) and the {what} was not named: the start resolves no default location, \
                 so a test names every one under a temporary directory (the binary reads them from COHOST_TEST_ROOT)"
            )
        })
    };
    let root = named("checkout root", given.root)?;
    let data_dir = named("data directory", given.data_dir)?;
    let key_file = named("key file", given.key_file)?;
    let ui_dir = named("UI directory", given.ui_dir)?;
    let docs_dir = named("docs directory", given.docs_dir)?;
    let temp = canonical_temp(temp, around)?;
    for (what, path) in [
        ("checkout root", &root),
        ("data directory", &data_dir),
        ("key file", &key_file),
        ("UI directory", &ui_dir),
        ("docs directory", &docs_dir),
    ] {
        let refused = |why: String| {
            format!(
                "the {what} {} is refused in a test run: {why}",
                path.display()
            )
        };
        let resolved = under_temp(path, &temp).map_err(refused)?;
        refuse_real_default(&resolved, around).map_err(refused)?;
    }
    let layout = Layout::Checkout { root };
    Ok(Locations {
        seed_dir: layout.seed_dir(),
        layout,
        data_dir,
        key_file: Some(key_file),
        ui_dir,
        docs_dir,
    })
}
