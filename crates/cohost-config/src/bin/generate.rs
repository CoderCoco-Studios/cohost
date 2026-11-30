//! Writes the files `build:native` generates from this crate into the directory given as the one argument (CORE-SCH-002):
//! `config.schema.json`, `config.d.ts`, `constants.js` and `constants.d.ts`.

use cohost_config::schema::emit;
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
        ("config.schema.json", emit::config_schema_json()),
        ("config.d.ts", emit::config_d_ts()),
        ("constants.js", emit::constants_js()),
        ("constants.d.ts", emit::constants_d_ts()),
    ] {
        fs::write(dir.join(name), text).unwrap_or_else(|e| panic!("write {name}: {e}"));
    }
}
