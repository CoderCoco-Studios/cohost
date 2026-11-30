//! Where the configuration and the data live (CFG-DIR-001, CFG-DIR-002, CFG-DIR-006, CFG-DIR-007).

use crate::error::CoreError;
use std::path::{Path, PathBuf};

/// Walk up from `start` to the nearest directory containing `pnpm-workspace.yaml`.
// @spec CFG-DIR-001
pub fn find_workspace_root(start: &Path) -> Option<PathBuf> {
    let mut dir = std::path::absolute(start).ok()?;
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
    find_workspace_root(cwd).unwrap_or_else(|| cwd.to_path_buf())
}

/// The configuration directory: `config_dir_env` (the process's `CONFIG_DIR`) when set, else `config` under the workspace root.
// @spec CFG-DIR-001, CFG-DIR-002
pub fn config_dir_in(config_dir_env: Option<&str>, cwd: &Path) -> PathBuf {
    match config_dir_env {
        Some(dir) if !dir.is_empty() => {
            std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(dir))
        }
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
        Some(dir) if !dir.is_empty() => {
            Ok(std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(dir)))
        }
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
