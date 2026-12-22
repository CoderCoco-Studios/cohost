//! The directories in the data folder that the control plane creates itself, so they belong to its user: the folders the containers mount before a Compose
//! command that can create a container (CTRL-RUNTIME-016) and `memory` before the `reflect` one-shot (CTRL-STACK-061).

use crate::util::errno_name;
use std::path::Path;

/// Where a control-plane warning goes when the caller gives no logger: one plain line on standard error.
pub fn stderr_warn(msg: &str) {
    eprintln!("warning: {msg}");
}

/// The folders under the data folder that a `${COHOST_DATA_DIR}/<name>` bind mount names and Compose would create when missing.
pub const MOUNTED_DIRS: [&str; 4] = ["logs", "chat", "avatar", "mouth/outputs"];

/// Creates each of [`MOUNTED_DIRS`] in the data folder `data` (`mkdir -p`, as the user running the control plane), so that the
/// directory a bind mount names is the owner's and not made by the Docker daemon as root: the owner of a folder can remove what a
/// container, which runs as root, wrote in it. A failure is a warning for that folder: the others are still made and the command
/// still runs.
// @spec CTRL-RUNTIME-016
pub fn ensure_mounted_dirs(data: &Path, warn: &dyn Fn(&str)) {
    for name in MOUNTED_DIRS {
        let dir = data.join(name);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            warn(&format!(
                "cannot create {} ({}); Compose may create it as root",
                dir.display(),
                errno_name(&e)
            ));
        }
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
