//! What the app asks of the process and the machine: its arguments, and, to open an address in the owner's browser (DESK-WV-001,
//! DESK-WV-005), whether a program is on `PATH` and to start one with an address. They live here so that the desktop crate reads no environment variable and starts no
//! process of its own (DESK-PROC-002, DESK-HEAD-002); `main` of the app's binary wires them to the library's `Opener`.
use std::collections::BTreeMap;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The arguments after the program's name, lossily as text.
pub fn process_args() -> Vec<String> {
    std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// True when `program` is an executable on `PATH`.
pub fn program_on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        if dir.as_os_str().is_empty() {
            return false;
        }
        CString::new(dir.join(program).as_os_str().as_bytes())
            // SAFETY: `access` reads a NUL-terminated path that lives for the call.
            .is_ok_and(|p| unsafe { libc::access(p.as_ptr(), libc::X_OK) } == 0)
    })
}

/// The host environment made from `env` (DSRV-PROC-016): what a program of the host is started with. An AppImage's launcher points
/// the library, program and data search paths at the bundle, which suits the app and breaks a host program that loads the bundle's
/// older libraries. Where `APPDIR` is set and not empty, every `:`-separated entry that is `APPDIR` or a path under it is taken out of
/// every variable, a variable that lost an entry and has no non-empty entry left is dropped, and `GTK_THEME`, which the launcher sets,
/// is dropped. Without `APPDIR` the environment is returned as it is.
// @spec DSRV-PROC-016
pub fn host_env(env: BTreeMap<String, String>) -> BTreeMap<String, String> {
    let Some(app) = env
        .get("APPDIR")
        .map(|a| a.trim_end_matches('/').to_string())
        .filter(|a| !a.is_empty())
    else {
        return env;
    };
    let inside = |entry: &str| {
        entry
            .strip_prefix(app.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    env.into_iter()
        .filter(|(name, _)| name != "GTK_THEME")
        .filter_map(|(name, value)| {
            if !value.split(':').any(inside) {
                return Some((name, value));
            }
            let kept: Vec<&str> = value.split(':').filter(|e| !inside(e)).collect();
            if kept.iter().all(|e| e.is_empty()) {
                return None;
            }
            Some((name, kept.join(":")))
        })
        .collect()
}

/// The host environment of this process (DSRV-PROC-016, DSRV-STK-009): its variables, lossily as text, through [`host_env`].
pub fn process_host_env() -> BTreeMap<String, String> {
    host_env(crate::stack::lossy_env(std::env::vars_os()))
}

/// The graphics settings the app gives itself inside WSL (DESK-PROC-026), as the variables to set: with `wsl` (`WSL_DISTRO_NAME`)
/// not empty, `GALLIUM_DRIVER=d3d12`, so that the webview renders on the GPU, and `GDK_BACKEND=x11`, so that WSLg frames the
/// window, each only where the owner's value (`gallium`, `gdk`) is unset or empty. Outside WSL, none.
// @spec DESK-PROC-026
pub fn wsl_graphics_defaults(
    wsl: Option<&str>,
    gallium: Option<&str>,
    gdk: Option<&str>,
) -> Vec<(&'static str, &'static str)> {
    if wsl.is_none_or(str::is_empty) {
        return Vec::new();
    }
    [
        ("GALLIUM_DRIVER", "d3d12", gallium),
        ("GDK_BACKEND", "x11", gdk),
    ]
    .into_iter()
    .filter(|(_, _, given)| given.is_none_or(str::is_empty))
    .map(|(name, value, _)| (name, value))
    .collect()
}

/// Sets the graphics defaults of [`wsl_graphics_defaults`] in this process's environment.
///
/// # Safety
/// The caller is `main` of the app's binary, at its first statement: no other thread exists yet, so nothing reads or writes the
/// environment while it changes.
// @spec DESK-PROC-026
pub unsafe fn set_wsl_graphics_defaults_first_in_main() {
    let read = |name: &str| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned());
    let (wsl, gallium, gdk) = (
        read("WSL_DISTRO_NAME"),
        read("GALLIUM_DRIVER"),
        read("GDK_BACKEND"),
    );
    for (name, value) in wsl_graphics_defaults(wsl.as_deref(), gallium.as_deref(), gdk.as_deref()) {
        // SAFETY: the caller's contract: this process has one thread.
        unsafe { std::env::set_var(name, value) };
    }
}

/// True when `name` is the name an AppImage gives the folder it unpacks itself to: `appimage_extracted_` and 32 lowercase hex digits.
fn is_unpacked_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .and_then(|n| n.strip_prefix("appimage_extracted_"))
        .is_some_and(|hex| {
            hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// The unpacked folders of earlier builds beside `appdir` (DESK-PROC-025): where `appdir` is itself an unpacked AppImage folder, the
/// other entries of its parent that have such a name, are directories and not links, belong to `uid`, contain `usr/bin/cohost` and
/// hold none of `running`, the executables of the running processes. Sorted by path.
// @spec DESK-PROC-025
pub fn stale_unpacked(appdir: &Path, uid: u32, running: &[PathBuf]) -> Vec<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let (Some(own), Some(parent)) = (appdir.file_name(), appdir.parent()) else {
        return Vec::new();
    };
    if !is_unpacked_name(own) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut stale: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name() != own && is_unpacked_name(&e.file_name()))
        .map(|e| e.path())
        .filter(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.uid() == uid)
                && std::fs::symlink_metadata(p.join("usr/bin/cohost")).is_ok_and(|m| m.is_file())
                && !running.iter().any(|exe| exe.starts_with(p))
        })
        .collect();
    stale.sort();
    stale
}

/// The executable of every running process this process may see, from `/proc`.
fn running_executables() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .filter_map(|e| std::fs::read_link(e.path().join("exe")).ok())
        .collect()
}

/// Removes the unpacked folders of earlier builds (DESK-PROC-025) on a thread of its own, which the caller does not wait for, and
/// gives each folder it could not remove to `warn`. A test run, and a process that is not armed, removes nothing.
// @spec DESK-PROC-025
pub fn remove_stale_unpacked(warn: impl Fn(&str) + Send + 'static) {
    if !crate::locations::armed() || crate::start::process_is_test_run() {
        return;
    }
    let Some(appdir) = std::env::var_os("APPDIR").filter(|a| !a.is_empty()) else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("unpacked-cleanup".into())
        .spawn(move || {
            // SAFETY: `getuid` has no preconditions.
            let uid = unsafe { libc::getuid() };
            // A trailing slash is not a component, so the folder's name is read the same with one.
            let appdir: PathBuf = Path::new(&appdir).components().collect();
            for dir in stale_unpacked(&appdir, uid, &running_executables()) {
                if let Err(e) = std::fs::remove_dir_all(&dir) {
                    warn(&format!(
                        "the unpacked folder {} of an earlier build was not removed: {e}",
                        dir.display()
                    ));
                }
            }
        });
    drop(spawned);
}

/// Starts `program` with `address` as its one argument, with the host environment (DSRV-PROC-016), in its own process group with its input and output discarded, and does not wait
/// for it: it is reaped on a thread of its own. A test run starts no program (DSRV-LOC-001: it is a test run when not armed or when
/// `COHOST_TEST_ENV` is set). Only a process that `main` of the app's binary armed, and that is not a test run, starts one.
pub fn spawn_with_address(program: &str, address: &str) -> std::io::Result<()> {
    if !crate::locations::armed() || crate::start::process_is_test_run() {
        return Err(std::io::Error::other(
            "the process is not armed or is a test run, so it starts no browser opener",
        ));
    }
    let mut child = Command::new(program)
        .arg(address)
        .env_clear()
        .envs(process_host_env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
