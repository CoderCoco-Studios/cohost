//! Which Docker executable every command runs (CTRL-STACK-012).

use crate::compose::DockerSetting;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockerBin {
    Found(String),
    /// Why none could be chosen.
    Missing(String),
}

/// True when `name` is a file in a directory of `env["PATH"]` that the calling user may execute (`access(X_OK)`, as Node checks it).
pub fn on_path_default(name: &str, env: &BTreeMap<String, String>) -> bool {
    let Some(path) = env.get("PATH") else {
        return false;
    };
    path.split(':').filter(|d| !d.is_empty()).any(|dir| {
        let file = std::path::Path::new(dir).join(name);
        std::fs::metadata(&file).is_ok_and(|m| m.is_file()) && executable_by_me(&file)
    })
}

fn executable_by_me(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is a valid NUL-terminated path that outlives the call.
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

pub const DOCKER_NOT_FOUND: &str = "Docker not found: neither docker nor docker.exe is on PATH (the setting stack.docker_bin is auto); install Docker, or set stack.docker_bin to the one you have";

/// The executable names `stack.docker_bin` may select, in the order `auto` looks for them.
pub const DOCKER_PROGRAMS: [&str; 2] = ["docker", "docker.exe"];

/// The executable `stack.docker_bin` names (`docker` or `docker.exe`), and under `auto` `docker` when it is on the path, else
/// `docker.exe` (the Windows Docker Desktop CLI seen from WSL2). The setting is a choice of two names, never a path.
// @spec CTRL-STACK-012
pub fn resolve_docker_bin(
    setting: DockerSetting,
    env: &BTreeMap<String, String>,
    on_path: impl Fn(&str, &BTreeMap<String, String>) -> bool,
) -> DockerBin {
    let named = match setting {
        DockerSetting::Docker => Some("docker"),
        DockerSetting::DockerExe => Some("docker.exe"),
        DockerSetting::Auto => None,
    };
    match named {
        Some(name) if on_path(name, env) => DockerBin::Found(name.to_string()),
        Some(name) => DockerBin::Missing(format!(
            "Docker not found: {name} is not on PATH (the setting stack.docker_bin is {name})"
        )),
        None => DOCKER_PROGRAMS
            .into_iter()
            .find(|n| on_path(n, env))
            .map(|n| DockerBin::Found(n.to_string()))
            .unwrap_or_else(|| DockerBin::Missing(DOCKER_NOT_FOUND.to_string())),
    }
}
