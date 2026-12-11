//! The raise nonce and its file (DESK-PROC-014 to -016, -019, -021): the secret that lets a second launch ask the running app to raise
//! its window. It is held in memory for the life of the process and written to one file in the data directory the library resolves, which
//! only the owner can read; it is written nowhere else and appears in no `Debug` output, warning or error text.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cohost_dashboard::embed::LocationRefused;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The nonce's size before it is written in base64url (DESK-PROC-014).
pub const NONCE_BYTES: usize = 32;

/// 32 random bytes written in base64url. It has no `PartialEq` and shows nothing when printed: it is compared only by `matches`.
#[derive(Clone)]
pub struct RaiseNonce(String);

impl RaiseNonce {
    /// A new nonce from the operating system's random source.
    pub fn generate() -> Result<RaiseNonce, String> {
        let mut bytes = [0u8; NONCE_BYTES];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        Ok(RaiseNonce(URL_SAFE_NO_PAD.encode(bytes)))
    }

    /// Whether `presented` is this nonce, compared in constant time: every byte of the nonce is read whatever the first difference, and
    /// a difference in length counts as one.
    pub fn matches(&self, presented: &[u8]) -> bool {
        let own = self.0.as_bytes();
        let mut diff = own.len() ^ presented.len();
        for (i, b) in own.iter().enumerate() {
            diff |= usize::from(b ^ presented.get(i).copied().unwrap_or(0));
        }
        std::hint::black_box(diff) == 0
    }

    fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RaiseNonce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RaiseNonce(..)")
    }
}

/// `<data directory>/app/raise-nonce` (DESK-PROC-014, DESK-PROC-017).
pub fn nonce_path(data_dir: &Path) -> PathBuf {
    data_dir.join("app").join("raise-nonce")
}

/// The nonce the process holds, if any, and the file it wrote.
#[derive(Debug)]
pub struct Held {
    nonce: Option<RaiseNonce>,
    path: Option<PathBuf>,
}

impl Held {
    fn none() -> Held {
        Held {
            nonce: None,
            path: None,
        }
    }

    /// The nonce, none when the file could not be written or no data directory is named (DESK-PROC-015, DESK-PROC-021).
    pub fn nonce(&self) -> Option<&RaiseNonce> {
        self.nonce.as_ref()
    }

    /// The file the nonce was written to.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Deletes the file when it still holds this process's nonce and leaves a file that holds anything else; whether it deleted one.
    ///
    /// Precondition: the caller still holds the server's listeners. Once the port is free another instance may start and write its own
    /// nonce between this read and the delete, so the run loop calls this before it stops the server (DESK-PROC-016).
    // @spec DESK-PROC-016
    pub fn retire(&self) -> std::io::Result<bool> {
        let (Some(nonce), Some(path)) = (&self.nonce, &self.path) else {
            return Ok(false);
        };
        match std::fs::read(path) {
            Ok(content) if nonce.matches(&content) => {
                std::fs::remove_file(path)?;
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// Makes the nonce and writes it to `<data directory>/app/raise-nonce` with mode 0600 through a temporary file in that directory and a
/// rename, creating a missing directory with mode 0700. `data_dir` is what the library resolved (`embed::resolve_data_dir`). When the
/// file cannot be written, or no data directory is named, `warn` gets one line naming the cause and the process holds no nonce.
// @spec DESK-PROC-014, DESK-PROC-015, DESK-PROC-021, DESK-PROC-019
pub fn publish(data_dir: Result<PathBuf, LocationRefused>, warn: &dyn Fn(&str)) -> Held {
    let dir = match data_dir {
        Ok(d) => d,
        Err(cause) => {
            warn(&format!(
                "no raise nonce file was written, so a second launch cannot raise this app's window: {cause}"
            ));
            return Held::none();
        }
    };
    let path = nonce_path(&dir);
    let nonce = match RaiseNonce::generate() {
        Ok(n) => n,
        Err(cause) => {
            warn(&format!(
                "the raise nonce file {} was not written, so a second launch cannot raise this app's window: the random source failed: {cause}",
                path.display()
            ));
            return Held::none();
        }
    };
    match write_private(&path, nonce.text()) {
        Ok(()) => Held {
            nonce: Some(nonce),
            path: Some(path),
        },
        Err(cause) => {
            warn(&format!(
                "the raise nonce file {} was not written, so a second launch cannot raise this app's window: {cause}",
                path.display()
            ));
            Held::none()
        }
    }
}

static TEMPORARIES: AtomicU64 = AtomicU64::new(0);

/// `content` at `path` with mode 0600: the directory made with mode 0700 when missing, a temporary file beside the target, then a rename.
fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    // The data directory and its ancestors, when missing, take the default mode as the store makes them; only `app/` is private.
    if let Some(data) = dir.parent() {
        std::fs::create_dir_all(data)?;
    }
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .or_else(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() {
                Ok(())
            } else {
                Err(e)
            }
        })?;
    let temporary = dir.join(format!(
        ".raise-nonce.{}.{}.tmp",
        std::process::id(),
        TEMPORARIES.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}
