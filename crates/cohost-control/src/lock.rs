//! The lifecycle lock (CTRL-LOCK-001 to 003, CTRL-LOCK-005): one lock across the dashboard and `cohostctl`, so two lifecycle actions (stack or service)
//! never run at once. A file under the data directory names the holder; a file whose process is gone is stale and is replaced. It is
//! taken at the entry point, around a whole action, never inside the controllers.

use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub const LOCK_FILE: &str = "control.lock";

/// Who holds the lifecycle lock, as the lock file records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockHolder {
    pub pid: u32,
    pub by: String,
    pub action: String,
    pub started_at: i64,
}

impl LockHolder {
    fn to_json(&self) -> Value {
        json!({"pid": self.pid, "by": self.by, "action": self.action, "startedAt": self.started_at})
    }

    fn parse(text: &str) -> Option<LockHolder> {
        let v: Value = serde_json::from_str(text).ok()?;
        let pid = u32::try_from(v["pid"].as_u64()?).ok().filter(|p| *p > 0)?;
        let started_at = v["startedAt"]
            .as_i64()
            .or_else(|| v["startedAt"].as_f64().map(|f| f as i64))?;
        Some(LockHolder {
            pid,
            by: v["by"].as_str()?.to_string(),
            action: v["action"].as_str()?.to_string(),
            started_at,
        })
    }
}

type Alive = Box<dyn Fn(u32) -> bool + Send + Sync>;
type Now = Box<dyn Fn() -> i64 + Send + Sync>;

pub struct LockOptions {
    /// The entry point taking the lock: `dashboard` or `cohostctl`.
    pub by: String,
    /// The directory of the lock file; `data/` under the workspace root by default (under the working directory outside a workspace),
    /// so every entry point takes the same file whatever directory it is started from.
    pub dir: Option<PathBuf>,
    pub pid: Option<u32>,
    /// Whether a process exists (tests); a signal 0 to the pid by default.
    pub alive: Option<Alive>,
    /// The wall-clock stamp recorded for display only (milliseconds since the epoch).
    pub now: Option<Now>,
}

/// Whether a process exists: a signal 0 reaches it, or is refused for permission (it exists, as another user's).
fn process_alive(pid: u32) -> bool {
    // A pid that is not a positive i32 names no process: cast to a negative number it would reach a process group, or every process.
    let Ok(p) = i32::try_from(pid) else {
        return false;
    };
    if p <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks that the pid can be signalled.
    let r = unsafe { libc::kill(p, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// The held lock: dropping it, or `release`, removes the file while it still names this holder.
pub struct LockGuard {
    file: PathBuf,
    mine: LockHolder,
    released: AtomicBool,
}

impl LockGuard {
    /// Removes the file only while it still names this holder; safe to call twice.
    pub fn release(&self) {
        if self.released.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&self.file)
            && LockHolder::parse(&text).as_ref() == Some(&self.mine)
        {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        self.release();
    }
}

/// Holds an exclusive advisory lock on a directory for as long as it lives.
struct DirLock(
    #[allow(
        dead_code,
        reason = "held only so the lock lives until the guard is dropped"
    )]
    std::fs::File,
);

fn serialise(dir: &std::path::Path) -> Result<DirLock, String> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(dir).map_err(|e| format!("cannot open {}: {e}", dir.display()))?;
    loop {
        // SAFETY: the descriptor is open for the call; the lock is released when the file is closed.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Ok(DirLock(f));
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(format!("cannot lock {}: {e}", dir.display()));
        }
    }
}

pub enum Acquire {
    Acquired(LockGuard),
    Busy { holder: LockHolder, detail: String },
}

pub struct LifecycleLock {
    by: String,
    dir: PathBuf,
    pid: u32,
    alive: Alive,
    now: Now,
}

impl LifecycleLock {
    // @spec CTRL-LOCK-001
    pub fn new(o: LockOptions) -> Self {
        Self {
            by: o.by,
            dir: o.dir.unwrap_or_else(|| {
                let cwd = std::env::current_dir().unwrap_or_default();
                cohost_config::paths::find_workspace_root(&cwd)
                    .unwrap_or(cwd)
                    .join("data")
            }),
            pid: o.pid.unwrap_or_else(std::process::id),
            alive: o.alive.unwrap_or_else(|| Box::new(process_alive)),
            now: o.now.unwrap_or_else(|| {
                Box::new(|| {
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64)
                })
            }),
        }
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join(LOCK_FILE)
    }

    // @spec CTRL-LOCK-001, CTRL-LOCK-002, CTRL-LOCK-003, CTRL-LOCK-005
    pub fn try_acquire(&self, action: &str) -> Result<Acquire, String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("cannot create {}: {e}", self.dir.display()))?;
        let file = self.file();
        // The check, the removal of a stale file and the creation are one step among the processes that use this implementation: an
        // advisory lock on the directory, released when `_serialised` is dropped. Without it a second acquirer can read the file
        // between its creation and its write, take it for stale and remove it.
        let _serialised = serialise(&self.dir)?;
        let mine = LockHolder {
            pid: self.pid,
            by: self.by.clone(),
            action: action.to_string(),
            started_at: (self.now)(),
        };
        for _ in 0..3 {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file)
            {
                Ok(mut f) => {
                    f.write_all(mine.to_json().to_string().as_bytes())
                        .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
                    return Ok(Acquire::Acquired(LockGuard {
                        file,
                        mine,
                        released: AtomicBool::new(false),
                    }));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(format!(
                        "cannot take the lifecycle lock {}: {e}",
                        file.display()
                    ));
                }
            }
            // Released between the two calls: try again.
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            if let Some(holder) = LockHolder::parse(&text)
                && (self.alive)(holder.pid)
            {
                let detail = format!(
                    "busy: {} held by {} (pid {})",
                    holder.action, holder.by, holder.pid
                );
                return Ok(Acquire::Busy { holder, detail });
            }
            // A holder that is gone, or a file that does not parse, is stale; another process may have removed it first.
            let _ = std::fs::remove_file(&file);
        }
        Err(format!("cannot take the lifecycle lock {}", file.display()))
    }
}
