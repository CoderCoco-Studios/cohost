//! Where the configuration and the data live (CFG-DIR-001, CFG-DIR-002, CFG-DIR-006 to CFG-DIR-010).

use crate::error::CoreError;
use std::path::{Path, PathBuf};

/// `path` as an absolute path without `.` and `..` segments, a relative one taken from `cwd`. The text alone is resolved and
/// the file system is not read, so `..` names the parent in the path as written and a symbolic link is not followed.
fn resolved(path: &Path, cwd: &Path) -> PathBuf {
    use std::path::Component;
    let joined = cwd.join(path);
    let absolute = std::path::absolute(&joined).unwrap_or(joined);
    let mut out = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            // `pop` leaves a root as it is, so `/..` is `/`.
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Walk up from `start` to the nearest directory containing `pnpm-workspace.yaml`.
// @spec CFG-DIR-001
pub fn find_workspace_root(start: &Path) -> Option<PathBuf> {
    let mut dir = resolved(start, &cwd());
    loop {
        if dir.join("pnpm-workspace.yaml").exists() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// The user's home directory: `home_env` (the process's `HOME`) when it is an absolute path, else what `user_db` reads, the home
/// directory of the user's entry in the system's user database (CFG-DIR-007), which is read only when `HOME` does not decide.
// @spec CFG-DIR-007
pub fn home_dir_of(
    home_env: Option<&str>,
    user_db: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    match home_env {
        Some(h) if Path::new(h).is_absolute() => Some(PathBuf::from(h)),
        _ => user_db(),
    }
}

/// The home directory of the user the process runs as, from the system's user database, when it is an absolute path.
#[cfg(unix)]
pub fn user_database_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut size = 16 * 1024;
    let home = loop {
        let mut buf = vec![0u8; size];
        // SAFETY: `pwd` and `buf` outlive the call, `buf.len()` is its size, and `pw_dir`, which points into `buf`, is copied out
        // before `buf` is dropped, and only when the call reports an entry.
        let (rc, home) = unsafe {
            let mut pwd: libc::passwd = std::mem::zeroed();
            let mut found: *mut libc::passwd = std::ptr::null_mut();
            let rc = libc::getpwuid_r(
                libc::getuid(),
                &mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut found,
            );
            let home = (rc == 0 && !found.is_null() && !pwd.pw_dir.is_null())
                .then(|| std::ffi::CStr::from_ptr(pwd.pw_dir).to_bytes().to_vec());
            (rc, home)
        };
        // A buffer too small for the entry is retried with one twice its size, up to 1 MiB.
        if rc == libc::ERANGE && size < 1024 * 1024 {
            size *= 2;
            continue;
        }
        break home?;
    };
    let home = PathBuf::from(std::ffi::OsStr::from_bytes(&home));
    home.is_absolute().then_some(home)
}

/// No user database is read outside Unix.
#[cfg(not(unix))]
pub fn user_database_home() -> Option<PathBuf> {
    None
}

/// The per-user data folder: `cohost` under `xdg_data_home` when that is an absolute path, else `.local/share/cohost` under
/// `home`; an error naming `HOME` when neither gives one.
fn per_user_data_dir(
    xdg_data_home: Option<&str>,
    home: Option<&Path>,
) -> Result<PathBuf, CoreError> {
    if let Some(x) = xdg_data_home.filter(|x| Path::new(x).is_absolute()) {
        return Ok(resolved(Path::new(x), Path::new("/")).join("cohost"));
    }
    match home {
        Some(h) if h.is_absolute() => Ok(h.join(".local").join("share").join("cohost")),
        _ => Err(CoreError::new(
            "data-dir-home",
            "no data folder: XDG_DATA_HOME is not an absolute path and HOME names no home directory (nor does the user database)",
        )),
    }
}

/// The command-line argument that names the configuration directory.
pub const CONFIG_DIR_FLAG: &str = "--config-dir";

fn bad_argument(fault: &str) -> CoreError {
    CoreError::new(
        "config-dir-argument",
        format!(
            "{CONFIG_DIR_FLAG} {fault}: give it once, as {CONFIG_DIR_FLAG} <path> or {CONFIG_DIR_FLAG}=<path>, naming the folder that holds settings.json"
        ),
    )
}

/// The directory `--config-dir` names among `args` (a program's arguments after its script), wherever it stands: the next
/// argument (`--config-dir <path>`) or the text after `=` (`--config-dir=<path>`). `None` when the argument is absent. A value
/// that is missing (no next argument, or one that starts with `-`) or empty, and an argument given more than once, is an error:
/// a caller never falls back from it. Every other argument is left alone.
// @spec CFG-DIR-009, CFG-DIR-010
pub fn config_dir_arg(args: &[String]) -> Result<Option<String>, CoreError> {
    let assigned = format!("{CONFIG_DIR_FLAG}=");
    let mut found: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let value = if arg == CONFIG_DIR_FLAG {
            i += 1;
            match args.get(i) {
                Some(next) if next.is_empty() => return Err(bad_argument("has an empty value")),
                Some(next) if !next.starts_with('-') => next.clone(),
                _ => return Err(bad_argument("has no value")),
            }
        } else if let Some(rest) = arg.strip_prefix(&assigned) {
            if rest.is_empty() {
                return Err(bad_argument("has an empty value"));
            }
            rest.to_string()
        } else {
            i += 1;
            continue;
        };
        if found.is_some() {
            return Err(bad_argument("is given more than once"));
        }
        found = Some(value);
        i += 1;
    }
    Ok(found)
}

/// The configuration directory: `arg` (the `--config-dir` argument) when given; else, in the test environment only, `named`
/// (the process's `CONFIG_DIR`) when it is not empty; else `config` under `cwd`. A relative directory is taken from `cwd`.
/// Outside the test environment `named` has no effect.
// @spec CFG-DIR-001, CFG-DIR-002, CFG-DIR-008
pub fn config_dir_in(
    arg: Option<&str>,
    test_env: bool,
    named: Option<&str>,
    cwd: &Path,
) -> PathBuf {
    let named = if test_env { named } else { None };
    match arg.or(named) {
        Some(dir) if !dir.is_empty() => resolved(Path::new(dir), cwd),
        _ => resolved(cwd, cwd).join("config"),
    }
}

/// The data directory: the per-user data folder (`xdg_data_home`, the process's `XDG_DATA_HOME`, else `home`), or, in the test
/// environment, the directory `named` (the process's `COHOST_DATA_DIR`, a relative one taken from `cwd`), with no default there.
// @spec CFG-DIR-006, CFG-DIR-007
pub fn data_dir_in(
    test_env: bool,
    named: Option<&str>,
    xdg_data_home: Option<&str>,
    home: Option<&Path>,
    cwd: &Path,
) -> Result<PathBuf, CoreError> {
    if !test_env {
        return per_user_data_dir(xdg_data_home, home);
    }
    match named {
        Some(dir) if !dir.is_empty() => Ok(resolved(Path::new(dir), cwd)),
        _ => {
            let fixed = per_user_data_dir(xdg_data_home, home).map_or_else(
                |_| "(the per-user data folder)".to_string(),
                |d| d.display().to_string(),
            );
            Err(CoreError::new(
                "data-dir-required",
                format!(
                    "COHOST_TEST_ENV is set but COHOST_DATA_DIR is not: refusing the default data directory {fixed}; a test must point COHOST_DATA_DIR at a temporary directory"
                ),
            ))
        }
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn test_env() -> bool {
    env("COHOST_TEST_ENV").is_some_and(|v| !v.is_empty())
}

/// `config_dir_in` for the running process, whose arguments after its script are `args`.
// @spec CFG-DIR-001, CFG-DIR-008, CFG-DIR-009
pub fn config_dir(args: &[String]) -> Result<PathBuf, CoreError> {
    let arg = config_dir_arg(args)?;
    Ok(config_dir_in(
        arg.as_deref(),
        test_env(),
        env("CONFIG_DIR").as_deref(),
        &cwd(),
    ))
}

/// `data_dir_in` for the running process. The home directory is looked up only when `XDG_DATA_HOME` does not name the folder.
pub fn data_dir() -> Result<PathBuf, CoreError> {
    let xdg = env("XDG_DATA_HOME");
    let home = if xdg.as_deref().is_some_and(|x| Path::new(x).is_absolute()) {
        None
    } else {
        home_dir_of(env("HOME").as_deref(), user_database_home)
    };
    data_dir_in(
        test_env(),
        env("COHOST_DATA_DIR").as_deref(),
        xdg.as_deref(),
        home.as_deref(),
        &cwd(),
    )
}
