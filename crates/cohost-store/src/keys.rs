//! The master key file and the encryption of a value (STORE-KEY-001 to STORE-KEY-006).

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::error::StoreError;

/// The prefix of the key file's one line, and of the recovery key, which is the same text (STORE-KEY-001).
pub const KEY_PREFIX: &str = "cohost-key-1:";
const KEY_BYTES: usize = 32;

/// The 32-byte master key.
pub type Key = [u8; KEY_BYTES];

/// The key file's text for `key`: `cohost-key-1:` and the key in base64url without padding.
pub fn format_key(key: &Key) -> String {
    format!("{KEY_PREFIX}{}", URL_SAFE_NO_PAD.encode(key))
}

/// The key a key file's text or a recovery key holds, or `None` when the text is not of that form.
// @spec STORE-KEY-001
pub fn parse_key(text: &str) -> Option<Key> {
    let body = text.trim().strip_prefix(KEY_PREFIX)?;
    if body.is_empty()
        || !body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(body).ok()?;
    let key: Key = bytes.try_into().ok()?;
    (URL_SAFE_NO_PAD.encode(key) == body).then_some(key)
}

fn random<const N: usize>() -> Result<[u8; N], StoreError> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|e| StoreError::new("io", format!("no randomness: {e}")))?;
    Ok(out)
}

/// The key id: the first 16 lowercase hex digits of HMAC-SHA256 keyed with the key of `cohost/key-id/v1` (STORE-KEY-004).
// @spec STORE-KEY-004
pub fn key_id(key: &Key) -> String {
    let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key)
        .expect("HMAC takes a key of any length");
    mac.update(b"cohost/key-id/v1");
    hex::encode(mac.finalize().into_bytes())[..16].to_string()
}

/// Whether mode checks apply: not where the filesystem reports 0777 for every file (a drvfs checkout).
fn mode_checked(mode: u32) -> bool {
    mode & 0o777 != 0o777
}

/// Whether `mode` grants any permission to group or other, where modes are checked.
// @spec STORE-KEY-005
pub fn loose_mode(mode: u32) -> bool {
    mode_checked(mode) && mode & 0o077 != 0
}

/// Whether `mode` lets group or other write, where modes are checked.
pub fn writable_by_others(mode: u32) -> bool {
    mode_checked(mode) && mode & 0o022 != 0
}

/// Refuses a directory group or other can write (someone else could swap the files in it), naming it and `chmod 700`; does nothing
/// when it does not exist.
// @spec STORE-KEY-005
pub fn check_private_dir(dir: &Path, what: &str) -> Result<(), StoreError> {
    let Ok(meta) = fs::metadata(dir) else {
        return Ok(());
    };
    if writable_by_others(meta.mode()) {
        return Err(StoreError::new(
            "key-mode",
            format!(
                "the {what} directory {} can be written by other users; run: chmod 700 {}",
                dir.display(),
                dir.display()
            ),
        ));
    }
    Ok(())
}

/// The master key file (STORE-KEY-001): `.config/cohost/master.key` under `home`. The test environment names its own with
/// `COHOST_KEY_FILE` (`named`) and has no default: resolving one without it fails, so a test can never read or create the owner's key.
// @spec STORE-KEY-001
pub fn key_file_path(
    test_env: bool,
    named: Option<&str>,
    home: &Path,
) -> Result<PathBuf, StoreError> {
    let fixed = home.join(".config").join("cohost").join("master.key");
    if !test_env {
        return Ok(fixed);
    }
    match named {
        Some(n) if !n.is_empty() => Ok(std::path::absolute(n).unwrap_or_else(|_| PathBuf::from(n))),
        _ => Err(StoreError::new(
            "usage",
            format!(
                "COHOST_TEST_ENV is set but COHOST_KEY_FILE is not: refusing the default key file {}; a test must point COHOST_KEY_FILE at a temporary file",
                fixed.display()
            ),
        )),
    }
}

/// Reads the master key from `file`: `None` when the file does not exist. A file that grants group or other any permission is
/// refused (STORE-KEY-005), and one that does not hold a well-formed key is refused as the wrong key; the message never quotes it.
// @spec STORE-KEY-005
pub fn read_key_file(file: &Path) -> Result<Option<Key>, StoreError> {
    let mut f = match File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    // One descriptor for the mode check and the read, so the file checked is the file read.
    if loose_mode(f.metadata()?.mode()) {
        return Err(StoreError::new(
            "key-mode",
            format!(
                "the master key file {} can be read by other users; run: chmod 600 {}",
                file.display(),
                file.display()
            ),
        ));
    }
    let mut text = String::new();
    f.read_to_string(&mut text).map_err(|_| {
        StoreError::new(
            "key-wrong",
            format!(
                "the master key file {} does not hold a key of the form {KEY_PREFIX}<base64url>",
                file.display()
            ),
        )
    })?;
    parse_key(&text).map(Some).ok_or_else(|| {
        StoreError::new(
            "key-wrong",
            format!(
                "the master key file {} does not hold a key of the form {KEY_PREFIX}<base64url>",
                file.display()
            ),
        )
    })
}

fn temp_beside(file: &Path) -> Result<PathBuf, StoreError> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    Ok(dir.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        hex::encode(random::<4>()?)
    )))
}

/// Writes `key` as `file` so the file appears whole or not at all (STORE-KEY-002): the directory with mode 0700 when missing, a
/// temporary file with mode 0600 in it, then a hard link to the key file's name, removing the temporary file either way. Returns
/// `false`, writing nothing, when the key file already exists.
// @spec STORE-KEY-002
pub fn link_key_file(file: &Path, key: &Key) -> Result<bool, StoreError> {
    if let Some(dir) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let tmp = temp_beside(file)?;
    {
        use std::io::Write;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(format!("{}\n", format_key(key)).as_bytes())?;
    }
    let linked = fs::hard_link(&tmp, file);
    let _ = fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Creates the master key file with a new random key, or, when another program created it first, reads that program's key, retrying
/// for up to 2 s until it is well formed (STORE-KEY-002). Returns the key and whether this call made it.
// @spec STORE-KEY-002
pub fn create_key_file(file: &Path) -> Result<(Key, bool), StoreError> {
    let key: Key = random()?;
    if link_key_file(file, &key)? {
        return Ok((key, true));
    }
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match read_key_file(file) {
            Ok(Some(theirs)) => return Ok((theirs, false)),
            Ok(None) if Instant::now() > until => {
                return Err(StoreError::new(
                    "key-missing",
                    format!(
                        "the master key file {} disappeared while it was being read",
                        file.display()
                    ),
                ));
            }
            Err(e) if e.kind != "key-wrong" || Instant::now() > until => return Err(e),
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A value encrypted under the master key: the 12-byte nonce, the 16-byte GCM tag and the ciphertext.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub nonce: [u8; 12],
    pub tag: [u8; 16],
    pub ciphertext: Vec<u8>,
}

/// The associated data binding a value to its store, table and path or name (STORE-KEY-006).
pub fn aad_of(store_id: &str, table: &str, name: &str) -> Vec<u8> {
    format!("cohost/v1|{store_id}|{table}|{name}").into_bytes()
}

/// AES-256-GCM with a new random 12-byte nonce (STORE-KEY-006).
// @spec STORE-KEY-006
pub fn seal(key: &Key, aad: &[u8], plain: &[u8]) -> Result<Sealed, StoreError> {
    let nonce: [u8; 12] = random()?;
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| StoreError::new("key-wrong", "the master key is not 32 bytes"))?;
    let mut out = cipher
        .encrypt(&Nonce::from(nonce), Payload { msg: plain, aad })
        .map_err(|_| StoreError::new("io", "encryption failed"))?;
    let tag: [u8; 16] = out
        .split_off(out.len() - 16)
        .try_into()
        .expect("the tag is 16 bytes");
    Ok(Sealed {
        nonce,
        tag,
        ciphertext: out,
    })
}

/// Decrypts a sealed value; `None` when authentication fails (a wrong key, a tampered or moved row).
pub fn open(key: &Key, aad: &[u8], sealed: &Sealed) -> Option<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let mut input = sealed.ciphertext.clone();
    input.extend_from_slice(&sealed.tag);
    cipher
        .decrypt(&Nonce::from(sealed.nonce), Payload { msg: &input, aad })
        .ok()
}

/// Where the recovery-key notice goes: standard output when it is a terminal (`write`), and the pointer that replaces the key
/// otherwise on standard error (`warn`), so a redirected standard output (`config:export > file`) never receives it.
pub struct Notice {
    pub is_tty: bool,
    pub write: Box<dyn Fn(&str)>,
    pub warn: Box<dyn Fn(&str)>,
}

impl Notice {
    /// The process's own outlets (STORE-KEY-002): the key to a terminal on standard output, the pointer to standard error.
    pub fn process() -> Notice {
        use std::io::{IsTerminal, Write};
        Notice {
            is_tty: std::io::stdout().is_terminal(),
            write: Box::new(|t| {
                let mut o = std::io::stdout();
                let _ = o.write_all(t.as_bytes());
                let _ = o.flush();
            }),
            warn: Box::new(|t| {
                let _ = std::io::stderr().write_all(t.as_bytes());
            }),
        }
    }
}

/// Prints the recovery-key notice for a key this program created (STORE-KEY-002): to a terminal, the key and why to keep it;
/// otherwise only that one was created and how to see it. Never through a logger or the bus. Returns whether the key was shown.
// @spec STORE-KEY-002
pub fn recovery_notice(out: &Notice, key: &Key, headline: &str) -> bool {
    if out.is_tty {
        (out.write)(&format!(
            "{headline} Its recovery key is:\n\n  {}\n\nIt is the only way to recover the stored credentials if the key file is lost: keep it in a password manager.\n",
            format_key(key)
        ));
        return true;
    }
    (out.warn)("a recovery key was created; run mise run config:key -- --show\n");
    false
}

/// The default headline of the notice for a key a program created.
pub const NEW_KEY_HEADLINE: &str = "cohost created a new master key.";

/// A replacement key file staged beside the key file: a temporary file with mode 0600, renamed over it by `commit` (STORE-KEY-007).
pub struct StagedKey {
    pub path: PathBuf,
    target: PathBuf,
}

impl StagedKey {
    pub fn commit(self) -> Result<(), StoreError> {
        fs::rename(&self.path, &self.target)?;
        Ok(())
    }
    pub fn abort(self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Stages `key` as a replacement of `file` (STORE-KEY-007).
pub fn stage_key_file(file: &Path, key: &Key) -> Result<StagedKey, StoreError> {
    if let Some(dir) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let tmp = temp_beside(file)?;
    {
        use std::io::Write;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(format!("{}\n", format_key(key)).as_bytes())?;
    }
    Ok(StagedKey {
        path: tmp,
        target: file.to_path_buf(),
    })
}

/// Links the key file to `<file>.<label>-<stamp>` (mode 0600) and returns that name. A name already taken (two moves in one second)
/// is never overwritten: the next second's name is tried, as backups do.
pub fn keep_key_file(file: &Path, label: &str) -> Result<PathBuf, StoreError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    keep_key_file_at(file, label, now)
}

/// `keep_key_file` with the first second to try given, so two moves within one second can be tested exactly.
pub fn keep_key_file_at(file: &Path, label: &str, start_secs: i64) -> Result<PathBuf, StoreError> {
    use std::os::unix::fs::PermissionsExt;
    let mut at = start_secs;
    loop {
        let kept = PathBuf::from(format!(
            "{}.{label}-{}",
            file.display(),
            crate::paths::stamp(at)
        ));
        match fs::hard_link(file, &kept) {
            Ok(()) => {
                fs::set_permissions(&kept, fs::Permissions::from_mode(0o600))?;
                return Ok(kept);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => at += 1,
            Err(e) => return Err(e.into()),
        }
    }
}

/// Moves an existing key file aside (kept, since older backups may need it) before another is written in its place.
pub fn move_key_aside(file: &Path, label: &str) -> Result<(), StoreError> {
    if !file.exists() {
        return Ok(());
    }
    keep_key_file(file, label)?;
    fs::remove_file(file)?;
    Ok(())
}

/// A new random key.
pub fn new_key() -> Result<Key, StoreError> {
    random()
}
