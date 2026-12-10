//! A program's log file, `<dir>/<service>.log`, appended synchronously and rotated by size (CFG-LOG-012 to CFG-LOG-016, CFG-LOG-020,
//! CFG-LOG-021). Before each entry it stats the path: the size decides rotation, and a path that is gone or names another file than
//! the open descriptor is reopened. Nothing here panics: a failure warns once per episode through `warn` and is retried at the next
//! entry.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A failure as Node names it: the errno's name where there is one.
pub fn error_code(e: &io::Error) -> String {
    let named = e.raw_os_error().and_then(|n| {
        Some(match n {
            libc::ENOENT => "ENOENT",
            libc::EACCES => "EACCES",
            libc::EPERM => "EPERM",
            libc::EEXIST => "EEXIST",
            libc::ENOTDIR => "ENOTDIR",
            libc::EISDIR => "EISDIR",
            libc::ENOSPC => "ENOSPC",
            libc::EROFS => "EROFS",
            libc::EMFILE => "EMFILE",
            libc::ENFILE => "ENFILE",
            libc::EBUSY => "EBUSY",
            libc::ENOTEMPTY => "ENOTEMPTY",
            libc::EXDEV => "EXDEV",
            libc::EINVAL => "EINVAL",
            libc::EIO => "EIO",
            libc::EDQUOT => "EDQUOT",
            libc::ENAMETOOLONG => "ENAMETOOLONG",
            libc::ELOOP => "ELOOP",
            libc::EFBIG => "EFBIG",
            _ => return None,
        })
    });
    named.map_or_else(|| e.to_string(), str::to_string)
}

pub struct LogFile {
    dir: PathBuf,
    service: String,
    path: PathBuf,
    max_bytes: u64,
    max_files: u64,
    warn: Box<dyn Fn(&str) + Send + Sync>,
    file: Option<File>,
    ino: u64,
    dev: u64,
    write_failing: bool,
    rotate_failing: bool,
}

impl LogFile {
    pub fn new(
        dir: PathBuf,
        service: &str,
        max_bytes: u64,
        max_files: u64,
        warn: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Self {
        let path = dir.join(format!("{service}.log"));
        LogFile {
            dir,
            service: service.to_string(),
            path,
            max_bytes,
            max_files,
            warn,
            file: None,
            ino: 0,
            dev: 0,
            write_failing: false,
            rotate_failing: false,
        }
    }

    /// Appends one serialised entry (it ends in a line feed).
    // @spec CFG-LOG-012, CFG-LOG-013, CFG-LOG-014, CFG-LOG-015, CFG-LOG-016, CFG-LOG-020, CFG-LOG-021
    pub fn write(&mut self, line: &str) {
        let bytes = line.as_bytes();
        match self.append(bytes) {
            Ok(()) => self.write_failing = false,
            Err(e) => {
                self.file = None;
                if !self.write_failing {
                    (self.warn)(&format!(
                        "cannot write the log file {}: {}",
                        self.path.display(),
                        error_code(&e)
                    ));
                }
                self.write_failing = true;
            }
        }
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut st = match fs::metadata(&self.path) {
            Ok(m) => Some(m),
            // `statSync(path, { throwIfNoEntry: false })` takes a path below something that is not a directory as no entry too, so the
            // failure that follows is the directory's own (EEXIST from `mkdir`), as in Node.
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => None,
            Err(e) => return Err(e),
        };
        if self.file.is_some()
            && st
                .as_ref()
                .is_none_or(|m| m.ino() != self.ino || m.dev() != self.dev)
        {
            self.file = None; // deleted or replaced by hand
        }
        if let Some(m) = &st
            && m.len() > 0
            && m.len() + bytes.len() as u64 > self.max_bytes
            && self.rotate()
        {
            st = None;
        }
        if self.file.is_none() {
            self.open(st.is_none())?;
        }
        let Some(f) = self.file.as_mut() else {
            return Ok(());
        };
        f.write_all(bytes)
    }

    fn open(&mut self, fresh: bool) -> io::Result<()> {
        if !self.dir.is_dir() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o755)
                .create(&self.dir)?;
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o755))?;
        }
        let f = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o644)
            .open(&self.path)?;
        if fresh {
            f.set_permissions(fs::Permissions::from_mode(0o644))?;
        }
        let m = f.metadata()?;
        self.ino = m.ino();
        self.dev = m.dev();
        self.file = Some(f);
        Ok(())
    }

    fn numbered(&self) -> io::Result<Vec<u64>> {
        let prefix = format!("{}.", self.service);
        let mut found: Vec<u64> = fs::read_dir(&self.dir)?
            .filter_map(|e| {
                let name = e.ok()?.file_name().into_string().ok()?;
                let mid = name.strip_prefix(&prefix)?.strip_suffix(".log")?;
                (!mid.is_empty() && mid.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| mid.parse().ok())?
            })
            .collect();
        found.sort_unstable_by(|a, b| b.cmp(a));
        Ok(found)
    }

    fn at(&self, n: u64) -> PathBuf {
        self.dir.join(format!("{}.{n}.log", self.service))
    }

    /// Shifts `<service>.<n>.log` up one number from the highest down, moves `<service>.log` to `.1.log` and deletes every file
    /// numbered past `max_files`. True when the current file was moved away, so the entry goes to a new one.
    fn rotate(&mut self) -> bool {
        let mut at: PathBuf = self.path.clone();
        let result = (|| -> io::Result<bool> {
            // Shift only when `.1.log` is taken: after a failed `.log` rename the older files were already shifted, and a retry
            // must not move them up again.
            if self.at(1).exists() {
                for n in self.numbered()? {
                    at = self.at(n);
                    fs::rename(self.at(n), self.at(n + 1))?;
                }
            }
            self.file = None;
            at = self.path.clone();
            fs::rename(&self.path, self.at(1))?;
            for n in self.numbered()? {
                if n > self.max_files {
                    at = self.at(n);
                    fs::remove_file(self.at(n))?;
                }
            }
            Ok(true)
        })();
        match result {
            Ok(moved) => {
                self.rotate_failing = false;
                moved
            }
            Err(e) => {
                if !self.rotate_failing {
                    (self.warn)(&format!(
                        "cannot rotate the log file {}: {}",
                        Path::new(&at).display(),
                        error_code(&e)
                    ));
                }
                self.rotate_failing = true;
                // The file was moved when the failure came after its rename: a deletion past `max_files` that failed.
                !self.path.exists()
            }
        }
    }
}
