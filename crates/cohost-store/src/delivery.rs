//! The credentials message of a unit (settings-store STORE-DLV-002): what the control plane hands a started unit in memory, never on
//! disk, through `docker exec -i` into the container's `tmpfs` or a pipe to a host-run program. Built here because only the store can
//! decrypt; carried by the control plane.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cohost_config::projection::EARS_VERIFIER_PATH;
use cohost_config::secrets::secret_path_matches;
use cohost_config::units::UNIT_SETTINGS;
use serde_json::{Value, json};

use crate::error::StoreError;
use crate::store::{Store, Vault, read_sections, revision_of, secret_paths_of};

/// The largest message a unit accepts, bytes (STORE-DLV-002).
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;

/// The credential the `tts-pocket` container receives as `/run/cohost/hf_token` (STORE-DLV-006).
pub const POCKET_TOKEN_PATH: &str = "voice.pocket.hf_token";

/// A unit's credentials message (STORE-DLV-002).
#[derive(Clone, PartialEq, Eq)]
pub struct CredentialsMessage {
    pub unit: String,
    pub revision: i64,
    pub credentials: BTreeMap<String, String>,
    pub state_key: Option<String>,
}

/// A message prints the credential paths, never a value or the state key (STORE-SET-007).
impl std::fmt::Debug for CredentialsMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialsMessage")
            .field("unit", &self.unit)
            .field("revision", &self.revision)
            .field("credentials", &self.credentials.keys().collect::<Vec<_>>())
            .field("state_key", &self.state_key.as_ref().map(|_| "…"))
            .finish()
    }
}

impl CredentialsMessage {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"format": 1, "unit": self.unit, "revision": self.revision, "credentials": self.credentials});
        if let Some(k) = &self.state_key {
            v["state_key"] = json!(k);
        }
        v
    }
}

/// The message of `unit_id`, or `None` for a unit that declares no secret path and no state key. `credentials` holds each declared secret
/// path the store holds (the wildcard expanded to the servers of the stored `tools` section, a token of a server the section no longer
/// holds left out), plus `ears.http.verifier` from `keys.ears-listener` for `ears` alone; `state_key` is the unit's state key, created when
/// absent (STORE-STATE-001), for a unit whose entry sets `stateKey`.
// @spec STORE-DLV-002, STORE-STATE-001
pub fn credentials_message(
    store: &mut Store,
    unit_id: &str,
) -> Result<Option<CredentialsMessage>, StoreError> {
    let Some(unit) = UNIT_SETTINGS.iter().find(|u| u.id == unit_id) else {
        return Ok(None);
    };
    if unit.secrets.is_empty() && !unit.state_key {
        return Ok(None);
    }
    let state_key = if unit.state_key {
        Some(URL_SAFE_NO_PAD.encode(store.state_key(unit.id)?))
    } else {
        None
    };
    let (key, problem, store_id, file) = (
        store.key,
        store.key_problem.clone(),
        store.store_id.clone(),
        store.file.clone(),
    );
    store.db.read(|c| {
        let vault = Vault {
            key: key.as_ref(),
            problem: problem.as_ref(),
            store_id: &store_id,
            file: &file,
        };
        let sections = read_sections(c)?;
        let servers: Vec<String> = sections
            .get("tools")
            .and_then(|t| t.get("servers"))
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let mut credentials = BTreeMap::new();
        for path in secret_paths_of(c)? {
            if !unit.secrets.iter().any(|p| secret_path_matches(&path, p)) {
                continue;
            }
            if let Some(server) = path
                .strip_prefix("tools.servers.")
                .and_then(|r| r.strip_suffix(".token"))
                && !servers.iter().any(|s| s == server)
            {
                continue;
            }
            if let Some(plain) = vault.row(c, "secrets", &path)? {
                let value = String::from_utf8_lossy(&plain).into_owned();
                if !value.is_empty() {
                    credentials.insert(path, value);
                }
            }
        }
        if unit.id == "ears"
            && let Some(plain) = vault.row(c, "keys", "ears-listener")?
        {
            credentials.insert(
                EARS_VERIFIER_PATH.into(),
                String::from_utf8_lossy(&plain).into_owned(),
            );
        }
        Ok(Some(CredentialsMessage {
            unit: unit.id.into(),
            revision: revision_of(c)?,
            credentials,
            state_key,
        }))
    })
}

/// The message's text, refused when it is larger than `MAX_MESSAGE_BYTES` (the error names the unit, never a value).
pub fn message_text(message: &CredentialsMessage) -> Result<String, StoreError> {
    let text = message.to_json().to_string();
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(StoreError::new(
            "usage",
            format!(
                "the credentials message of {} is larger than {MAX_MESSAGE_BYTES} bytes",
                message.unit
            ),
        ));
    }
    Ok(text)
}

/// The Pocket engine's token (STORE-DLV-006): `voice.pocket.hf_token`, or the empty string when the store holds none.
// @spec STORE-DLV-006
pub fn pocket_token(store: &Store) -> Result<String, StoreError> {
    Ok(store.secret(POCKET_TOKEN_PATH)?.unwrap_or_default())
}
