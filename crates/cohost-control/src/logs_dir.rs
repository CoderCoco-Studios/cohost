//! The directories in the data folder that the control plane creates itself, so they belong to its user: `logs` before a Compose
//! command that can create a container (CTRL-RUNTIME-016) and `memory` before the `reflect` one-shot (CTRL-STACK-061).

use crate::util::errno_name;
use std::path::Path;

/// Where a control-plane warning goes when the caller gives no logger: one plain line on standard error.
pub fn stderr_warn(msg: &str) {
    eprintln!("warning: {msg}");
}

/// Creates `logs` in the data folder `data` (`mkdir -p`, as the user running the control plane) so the directory the
/// `${COHOST_DATA_DIR}/logs` bind mount names is the owner's and not made by Compose as root. A failure is a warning: the command
/// still runs.
// @spec CTRL-RUNTIME-016
pub fn ensure_logs_dir(data: &Path, warn: &dyn Fn(&str)) {
    let dir = data.join("logs");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        warn(&format!(
            "cannot create {} ({}); Compose may create it as root",
            dir.display(),
            errno_name(&e)
        ));
    }
}

/// Creates `memory` in the data folder `data` (`mkdir -p`, as the user running the control plane) before the `reflect` one-shot:
/// Compose does not create the directory its `${COHOST_DATA_DIR}/memory` bind mount names, and the app's user reads and removes the personality outbox the pass
/// leaves there. A failure stops the one-shot; the message names the directory and the cause.
// @spec CTRL-STACK-061
pub fn ensure_memory_dir(data: &Path) -> Result<(), String> {
    let dir = data.join("memory");
    std::fs::create_dir_all(&dir).map_err(|e| {
        format!(
            "cannot create {} ({}), where the reflection pass leaves the personality outbox",
            dir.display(),
            errno_name(&e)
        )
    })
}
