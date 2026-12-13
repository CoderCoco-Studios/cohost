//! The reflection pass's personality outbox (STORE-OUT-001, STORE-OUT-002): `reflect` cannot write the settings store, so it
//! leaves the whole new personality text here with the SHA-256 of the text it started from, and a store-owning program applies it
//! when the stored document still has that hash.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::CoreError;
use crate::json_text::holds_unpaired_surrogate;
use crate::schema::engine::UNPAIRED_SURROGATE;

/// The outbox's mode (STORE-OUT-001): readable by every user of the host.
const OUTBOX_MODE: u32 = 0o644;

/// The SHA-256 of a text's UTF-8 bytes, as lower-case hex.
pub fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// `<data>/memory/personality-outbox.json`.
pub fn outbox_path(data: &Path) -> PathBuf {
    data.join("memory").join("personality-outbox.json")
}

/// Write `{base, text}` to the outbox with mode 0644 through a rename, `base` the SHA-256 of `read_text`, the personality the pass
/// read from its projection, and `text` the new whole text. Returns the file written. The mode is set on the temporary file,
/// whatever the process's umask: the pass runs in a container as root and the app, which applies the outbox, runs as the owner and
/// must read it; personality text is not a credential (STORE-OUT-001). A text that holds an unpaired UTF-16
/// surrogate, as the crate's reader of boundary JSON marks one, is refused with the store write's problem, and nothing is written
/// (STORE-OUT-003).
// @spec STORE-OUT-001, STORE-OUT-003
pub fn write_personality_outbox(
    read_text: &str,
    text: &str,
    data: &Path,
) -> Result<PathBuf, CoreError> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    if holds_unpaired_surrogate(text) || holds_unpaired_surrogate(read_text) {
        return Err(CoreError::new(
            "plain",
            format!("the personality outbox was not written: personality: {UNPAIRED_SURROGATE}"),
        ));
    }
    let file = outbox_path(data);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(data.join("memory"))?;
    let body = format!("{}\n", json!({"base": sha256_hex(read_text), "text": text}));
    // The mode a file is created with is cut by the umask, and this file's is stated: it is set on the temporary file itself,
    // before the rename, so the outbox appears whole and readable at once.
    let tmp = file.with_file_name(format!(
        ".personality-outbox.json.{}.tmp",
        std::process::id()
    ));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(OUTBOX_MODE)
        .open(&tmp)
        .and_then(|mut f| {
            f.set_permissions(std::fs::Permissions::from_mode(OUTBOX_MODE))?;
            f.write_all(body.as_bytes())?;
            f.flush()
        })
        .and_then(|()| std::fs::rename(&tmp, &file));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(file)
}

/// The outbox at `file`, or `None` when there is none; one that is not `{base, text}` fails naming the file.
// @spec STORE-OUT-002
pub fn read_personality_outbox(file: &Path) -> Result<Option<Value>, CoreError> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let parsed: Option<Value> = serde_json::from_str(&text).ok();
    let valid = parsed.as_ref().and_then(|o| {
        let base = o.get("base")?.as_str()?;
        let text = o.get("text")?.as_str()?;
        (base.len() == 64
            && base
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .then(|| json!({"base": base, "text": text}))
    });
    valid.map(Some).ok_or_else(|| {
        CoreError::new(
            "plain",
            format!(
                "{} is not a personality outbox ({{base, text}})",
                file.display()
            ),
        )
    })
}
