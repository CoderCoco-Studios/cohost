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

fn root_or(cwd: &Path) -> PathBuf {
    let cwd = resolved(cwd, cwd);
    find_workspace_root(&cwd).unwrap_or(cwd)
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
/// (the process's `CONFIG_DIR`) when it is not empty; else `config` under the workspace root. A relative directory is taken
/// from `cwd`. Outside the test environment `named` has no effect.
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
        _ => root_or(cwd).join("config"),
    }
}

/// The data directory: `data` under the workspace root, or, in the test environment, the directory `named` (the process's
/// `COHOST_DATA_DIR`), with no default there.
// @spec CFG-DIR-006, CFG-DIR-007
pub fn data_dir_in(test_env: bool, named: Option<&str>, cwd: &Path) -> Result<PathBuf, CoreError> {
    let fixed = root_or(cwd).join("data");
    if !test_env {
        return Ok(fixed);
    }
    match named {
        Some(dir) if !dir.is_empty() => Ok(resolved(Path::new(dir), cwd)),
        _ => Err(CoreError::new(
            "data-dir-required",
            format!(
                "COHOST_TEST_ENV is set but COHOST_DATA_DIR is not: refusing the default data directory {}; a test must point COHOST_DATA_DIR at a temporary directory",
                fixed.display()
            ),
        )),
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

/// `data_dir_in` for the running process.
pub fn data_dir() -> Result<PathBuf, CoreError> {
    data_dir_in(test_env(), env("COHOST_DATA_DIR").as_deref(), &cwd())
}
