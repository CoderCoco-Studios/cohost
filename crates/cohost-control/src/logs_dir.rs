//! `data/logs` under the workspace root, created before a Compose command that can create a container (CTRL-RUNTIME-016).

use crate::util::errno_name;
use std::path::Path;

/// Where a control-plane warning goes when the caller gives no logger: one plain line on standard error.
pub fn stderr_warn(msg: &str) {
    eprintln!("warning: {msg}");
}

/// Creates `data/logs` under `root` (`mkdir -p`, as the user running the control plane) so the directory the `./data/logs` bind mount
/// names is the owner's and not made by Compose as root. A failure is a warning: the command still runs.
// @spec CTRL-RUNTIME-016
pub fn ensure_logs_dir(root: &Path, warn: &dyn Fn(&str)) {
    let dir = root.join("data").join("logs");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        warn(&format!(
            "cannot create {} ({}); Compose may create it as root",
            dir.display(),
            errno_name(&e)
        ));
    }
}
