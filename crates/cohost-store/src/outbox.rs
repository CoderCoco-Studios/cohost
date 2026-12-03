//! Applying the reflection pass's personality outbox (STORE-OUT-002).

use std::fs;
use std::path::Path;

use cohost_config::outbox::{outbox_path, read_personality_outbox, sha256_hex};

use crate::error::StoreError;
use crate::store::{ExpectedRevision, Store, StoreChange, WriteOptions, WriteResult};

/// What applying the reflection outbox did: nothing to apply, applied, or kept and why (`conflict` or `invalid`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutboxResult {
    None,
    Applied { revision: i64 },
    Kept { reason: String, message: String },
}

/// Applies the reflection pass's outbox (STORE-OUT-002). It first claims the outbox by renaming it to a private name, so an outbox a later
/// pass writes meanwhile is a new file this call never deletes. It takes the store revision before reading the personality, and writes the
/// outbox's `text` as the `personality` document only when the SHA-256 of that personality equals the outbox's `base` and the revision is
/// still the one it took; then it deletes the claimed file. Otherwise it puts the claimed outbox back (unless a newer one took its place)
/// and reports why: `conflict` when the personality or the store changed, `invalid` when the outbox is not `{base, text}` or the write is
/// refused. The caller logs the message and rewrites the personality projections after an apply.
// @spec STORE-OUT-002
pub fn apply_personality_outbox(
    store: &mut Store,
    data: &Path,
) -> Result<OutboxResult, StoreError> {
    apply_personality_outbox_between(store, data, |_| {})
}

/// `apply_personality_outbox` with a hook run once the outbox is claimed and the revision taken, before the personality is read: where
/// another program's write or a later reflection pass can land, so the claim's guarantees can be tested exactly.
pub fn apply_personality_outbox_between(
    store: &mut Store,
    data: &Path,
    between: impl FnOnce(&mut Store),
) -> Result<OutboxResult, StoreError> {
    let file = outbox_path(data);
    let mut tag = [0u8; 4];
    getrandom::fill(&mut tag).map_err(|e| StoreError::new("io", format!("no randomness: {e}")))?;
    let claimed = file.with_file_name(format!(
        "{}.applying-{}-{}",
        file.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id(),
        hex::encode(tag)
    ));
    let revision = store.revision()?;
    if let Err(e) = fs::rename(&file, &claimed) {
        return if e.kind() == std::io::ErrorKind::NotFound {
            Ok(OutboxResult::None)
        } else {
            Err(e.into())
        };
    }
    between(store);
    let give_back = || -> Result<(), StoreError> {
        match fs::hard_link(&claimed, &file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        fs::remove_file(&claimed)?;
        Ok(())
    };
    let kept = |reason: &str, message: String| OutboxResult::Kept {
        reason: reason.into(),
        message,
    };
    let outbox = match read_personality_outbox(&claimed) {
        Ok(Some(o)) => o,
        Ok(None) => {
            give_back()?;
            return Ok(OutboxResult::None);
        }
        Err(e) => {
            give_back()?;
            return Ok(kept(
                "invalid",
                format!(
                    "the reflection's block in {} was not applied: {}",
                    file.display(),
                    e.message
                ),
            ));
        }
    };
    let current = match store.personality() {
        Ok(p) => p.unwrap_or_default(),
        Err(e) => {
            give_back()?;
            return Err(e);
        }
    };
    if outbox.get("base").and_then(|b| b.as_str()) != Some(sha256_hex(&current).as_str()) {
        give_back()?;
        return Ok(kept(
            "conflict",
            format!(
                "the reflection's block in {} was not applied because the personality changed after the pass read it",
                file.display()
            ),
        ));
    }
    let text = outbox
        .get("text")
        .and_then(|t| t.as_str())
        .unwrap_or_default()
        .to_string();
    let change = StoreChange {
        personality: Some(Some(text)),
        ..StoreChange::default()
    };
    let written = match store.write(
        &change,
        &WriteOptions {
            expected_revision: Some(ExpectedRevision::Is(revision)),
            ..WriteOptions::default()
        },
    ) {
        Ok(w) => w,
        Err(e) => {
            give_back()?;
            return Err(e);
        }
    };
    match written {
        WriteResult::Committed { revision } => {
            fs::remove_file(&claimed)?;
            Ok(OutboxResult::Applied { revision })
        }
        WriteResult::Conflict { .. } => {
            give_back()?;
            Ok(kept(
                "conflict",
                format!(
                    "the reflection's block in {} was not applied because the settings store changed while it was applied; it is kept for the next try",
                    file.display()
                ),
            ))
        }
        WriteResult::Invalid { issues } => {
            give_back()?;
            let list = issues
                .iter()
                .map(|i| format!("{}: {}", i.path, i.message))
                .collect::<Vec<_>>()
                .join("; ");
            Ok(kept(
                "invalid",
                format!(
                    "the reflection's block in {} was not applied: {list}",
                    file.display()
                ),
            ))
        }
    }
}
