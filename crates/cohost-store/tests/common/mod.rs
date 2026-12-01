//! Helpers the store's integration tests share: a temporary data directory and key file, a store with the keys the schema requires.
#![allow(dead_code)]
use cohost_store::store::{Notice, Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;

pub struct Env {
    pub _dir: tempfile::TempDir,
    pub data: std::path::PathBuf,
    pub key: std::path::PathBuf,
    pub shown: Rc<RefCell<Vec<String>>>,
}

pub fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let keys = dir.path().join("keys");
    fs::create_dir_all(&keys).unwrap();
    fs::set_permissions(&keys, fs::Permissions::from_mode(0o700)).unwrap();
    Env {
        key: keys.join("master.key"),
        data,
        _dir: dir,
        shown: Rc::new(RefCell::new(Vec::new())),
    }
}

impl Env {
    pub fn opts(&self) -> StoreOptions {
        let mut o = StoreOptions::new(&self.data);
        o.key_file = Some(self.key.clone());
        let out = self.shown.clone();
        let warn = self.shown.clone();
        o.notice = Some(Notice {
            is_tty: true,
            write: Box::new(move |t| out.borrow_mut().push(t.to_string())),
            warn: Box::new(move |t| warn.borrow_mut().push(t.to_string())),
        });
        o.warn = Some(Box::new(|_| {}));
        o.seed = false;
        o
    }
    /// The store with the keys the schema requires (it has no default for a name, a model or the avatar's two links), written
    /// as a seed would be, and the revision back at 0 so a test counts its own writes.
    pub fn open(&self) -> Store {
        let mut s = Store::open(&self.opts()).unwrap();
        if s.sections().unwrap().is_empty() {
            let base = change_sections(json!({
                "cohost": {"name": "Coco", "streamer": "Sam"},
                "llm": {"model": "m", "embed_model": "e"},
                "vision": {"obs": {}},
                "avatar": {"vtube_studio": {}, "vmc": {}},
            }));
            assert!(matches!(
                s.write(&base, &WriteOptions::default()).unwrap(),
                WriteResult::Committed { .. }
            ));
            raw(self)
                .execute("UPDATE meta SET value = '0' WHERE key = 'revision'", [])
                .unwrap();
        }
        s
    }
}

/// The sections the baseline of `Env::open` writes.
pub const BASE_ROWS: usize = 4;

pub fn raw(e: &Env) -> rusqlite::Connection {
    rusqlite::Connection::open(e.data.join("store/cohost.db")).unwrap()
}

/// Leaves a section row as an older build could have: no validation.
pub fn plant(e: &Env, path: &str, doc: &Value) {
    raw(e)
        .execute("INSERT INTO sections (path, doc, updated_at) VALUES (?, ?, 'x') ON CONFLICT (path) DO UPDATE SET doc = excluded.doc", (path, doc.to_string()))
        .unwrap();
}

pub fn change_sections(v: Value) -> StoreChange {
    StoreChange {
        sections: v.as_object().cloned(),
        ..StoreChange::default()
    }
}
