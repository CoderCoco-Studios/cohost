//! Writes the file `build:native` generates from this crate into the directory given as the one argument: `control.manifest.json`
//! (CTRL-MANIFEST-007, native-core CORE-SCH-009).

use cohost_control::manifest::{CONTROL_MANIFEST_FILE, write_control_manifest};
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: generate <directory>"),
    );
    write_control_manifest(&dir).unwrap_or_else(|e| panic!("write {CONTROL_MANIFEST_FILE}: {e}"));
}
