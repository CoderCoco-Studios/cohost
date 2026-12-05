//! Writes the files `build:native` generates from this crate into the directory given as the one argument: `store.constants.js` and
//! `store.constants.d.ts`.

use std::fs;
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: generate <directory>"),
    );
    fs::create_dir_all(&dir).expect("create the output directory");
    for (name, text) in [
        (
            "store.constants.js",
            cohost_store::constants::constants_js(),
        ),
        (
            "store.constants.d.ts",
            cohost_store::constants::constants_d_ts(),
        ),
    ] {
        fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("write {name}: {e}"));
    }
}
