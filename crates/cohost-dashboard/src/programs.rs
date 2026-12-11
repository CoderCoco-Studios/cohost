//! What the app asks of the process and the machine: its arguments, and, to open an address in the owner's browser (DESK-WV-001,
//! DESK-WV-005), whether a program is on `PATH` and to start one with an address. They live here so that the desktop crate reads no environment variable and starts no
//! process of its own (DESK-PROC-002, DESK-HEAD-002); `main` of the app's binary wires them to the library's `Opener`.
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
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

/// Starts `program` with `address` as its one argument, in its own process group with its input and output discarded, and does not wait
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
