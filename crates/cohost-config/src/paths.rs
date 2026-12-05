//! Where the configuration and the data live (CFG-DIR-001, CFG-DIR-002, CFG-DIR-006, CFG-DIR-007).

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

/// The configuration directory: `config_dir_env` (the process's `CONFIG_DIR`) when set, else `config` under the workspace root.
// @spec CFG-DIR-001, CFG-DIR-002
pub fn config_dir_in(config_dir_env: Option<&str>, cwd: &Path) -> PathBuf {
    match config_dir_env {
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

/// `config_dir_in` for the running process.
pub fn config_dir() -> PathBuf {
    config_dir_in(env("CONFIG_DIR").as_deref(), &cwd())
}

/// `data_dir_in` for the running process.
pub fn data_dir() -> Result<PathBuf, CoreError> {
    data_dir_in(
        env("COHOST_TEST_ENV").is_some_and(|v| !v.is_empty()),
        env("COHOST_DATA_DIR").as_deref(),
        &cwd(),
    )
}
