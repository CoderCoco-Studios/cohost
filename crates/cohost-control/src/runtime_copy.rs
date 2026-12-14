//! The runtime copy of the Compose files (CTRL-STACK-062): every Docker Compose command runs in a folder of the data folder that holds
//! a copy of the shipped Compose files and of the container files they mount or build from, so no container mounts a path inside the
//! app's own resources (an AppImage's mount point changes on every start) and Compose looks for `.env` in a folder cohost owns.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The Compose files every layout ships, by name in the Compose files' directory.
const COMPOSE_FILES: [&str; 2] = ["docker-compose.yml", "docker-compose.gpu.yml"];
/// The development overlay, shipped in the checkout layout alone (CTRL-STACK-064).
pub const BUILD_OVERLAY: &str = "docker-compose.build.yml";
/// The container files the Compose file mounts: single files, by their path under the container files' directory.
const DOCKER_FILES: [&str; 1] = ["tts-pocket/entrypoint.sh"];
/// The container files' folders a Compose service builds from: every file under each is copied.
const DOCKER_TREES: [&str; 2] = ["stt-nemotron", "stt-kyutai"];

/// Where the shipped files a Compose command needs come from (dashboard-server DSRV-LOC-024): the Compose files' directory, the
/// container files' directory, and the checkout root in the checkout layout, which adds the development overlay and its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeFiles {
    /// The directory holding `docker-compose.yml` and `docker-compose.gpu.yml` (and, in a checkout, `docker-compose.build.yml`).
    pub compose_dir: PathBuf,
    /// The directory holding the container files (`tts-pocket/`, `stt-nemotron/`, `stt-kyutai/`).
    pub docker_dir: PathBuf,
    /// The checkout root in the checkout layout; `None` in the installed layout.
    pub checkout: Option<PathBuf>,
}

impl ComposeFiles {
    /// The installed layout's files: `compose/` and `docker/` of the resources folder.
    pub fn installed(resources: &Path) -> Self {
        Self {
            compose_dir: resources.join("compose"),
            docker_dir: resources.join("docker"),
            checkout: None,
        }
    }

    /// The checkout layout's files: the Compose files at the root and `docker/` under it.
    pub fn checkout(root: &Path) -> Self {
        Self {
            compose_dir: root.to_path_buf(),
            docker_dir: root.join("docker"),
            checkout: Some(root.to_path_buf()),
        }
    }

    /// The runtime copy's folder under the data folder: `runtime/<version>` in the installed layout, `runtime/checkout` in a checkout.
    pub fn runtime_dir(&self, data_dir: &Path, version: &str) -> PathBuf {
        let leaf = if self.checkout.is_some() {
            "checkout"
        } else {
            version
        };
        data_dir.join("runtime").join(leaf)
    }

    /// Every file the copy holds, as (path in the copy, the resource it copies), the Compose files first.
    fn entries(&self) -> Result<Vec<(PathBuf, PathBuf)>, String> {
        let mut out: Vec<(PathBuf, PathBuf)> = COMPOSE_FILES
            .iter()
            .map(|n| (PathBuf::from(n), self.compose_dir.join(n)))
            .collect();
        if self.checkout.is_some() {
            out.push((
                PathBuf::from(BUILD_OVERLAY),
                self.compose_dir.join(BUILD_OVERLAY),
            ));
        }
        for f in DOCKER_FILES {
            out.push((Path::new("docker").join(f), self.docker_dir.join(f)));
        }
        for tree in DOCKER_TREES {
            let mut stack = vec![PathBuf::from(tree)];
            while let Some(rel) = stack.pop() {
                let dir = self.docker_dir.join(&rel);
                let read = std::fs::read_dir(&dir)
                    .map_err(|e| format!("{} cannot be read: {e}", dir.display()))?;
                for entry in read {
                    let entry =
                        entry.map_err(|e| format!("{} cannot be read: {e}", dir.display()))?;
                    // A symbolic link is followed: a linked folder is copied as a folder.
                    let kind = std::fs::metadata(entry.path())
                        .map_err(|e| format!("{} cannot be read: {e}", entry.path().display()))?;
                    let child = rel.join(entry.file_name());
                    if kind.is_dir() {
                        stack.push(child);
                    } else {
                        out.push((
                            Path::new("docker").join(&child),
                            self.docker_dir.join(&child),
                        ));
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Writes the runtime copy in `dir` from `files` (CTRL-STACK-062): creates a missing folder, writes a file only when it is missing
/// or its bytes differ, through a temporary file in the same folder renamed over it, and removes any file under the copy's `docker/`
/// that has no resource. `Err` names the file and the cause; then no Compose command runs.
// @spec CTRL-STACK-062
pub fn write_runtime_copy(files: &ComposeFiles, dir: &Path) -> Result<(), String> {
    let entries = files.entries()?;
    for (rel, source) in &entries {
        let bytes = std::fs::read(source)
            .map_err(|e| format!("{} cannot be read: {e}", source.display()))?;
        let mode = copy_mode(source)?;
        let target = dir.join(rel);
        let same_mode = std::fs::metadata(&target).is_ok_and(|m| m.permissions() == mode);
        if same_mode && std::fs::read(&target).is_ok_and(|have| have == bytes) {
            continue;
        }
        let parent = target.parent().unwrap_or(dir);
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("{} cannot be created: {e}", parent.display()))?;
        let tmp = parent.join(format!(
            ".{}.{}.{}.tmp",
            rel.file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default(),
            std::process::id(),
            next()
        ));
        let written = std::fs::write(&tmp, &bytes)
            .and_then(|()| std::fs::set_permissions(&tmp, mode))
            .and_then(|()| std::fs::rename(&tmp, &target));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{} cannot be written: {e}", target.display()));
        }
    }
    remove_strays(&dir.join("docker"), Path::new(""), &entries)
}

/// The permission bits a copy of `source` gets: the resource's (the entry point stays executable), always writable by its owner so
/// the next rewrite can replace it.
fn copy_mode(source: &Path) -> Result<std::fs::Permissions, String> {
    let mut mode = std::fs::metadata(source)
        .map_err(|e| format!("{} cannot be read: {e}", source.display()))?
        .permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        mode.set_mode(mode.mode() | 0o200);
    }
    #[cfg(not(unix))]
    mode.set_readonly(false);
    Ok(mode)
}

/// Removes every file under `docker` of the copy that no entry names, and every folder left empty, keeping a temporary file
/// another command may still be writing.
fn remove_strays(root: &Path, rel: &Path, entries: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let dir = root.join(rel);
    let read = match std::fs::read_dir(&dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{} cannot be read: {e}", dir.display())),
    };
    for entry in read {
        let entry = entry.map_err(|e| format!("{} cannot be read: {e}", dir.display()))?;
        let child = rel.join(entry.file_name());
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if is_dir {
            remove_strays(root, &child, entries)?;
            if std::fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none()) {
                std::fs::remove_dir(&path)
                    .map_err(|e| format!("{} cannot be removed: {e}", path.display()))?;
            }
        } else if !is_live_temporary(&child, &path)
            && !entries
                .iter()
                .any(|(r, _)| *r == Path::new("docker").join(&child))
        {
            std::fs::remove_file(&path)
                .map_err(|e| format!("{} cannot be removed: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// How long a temporary file is taken to be another command's write in progress; an older one was left by a process that ended.
const TEMPORARY_LIFETIME: std::time::Duration = std::time::Duration::from_secs(600);

/// A temporary file another command may still be writing (younger than `TEMPORARY_LIFETIME`): never a stray, or its rename would fail.
fn is_live_temporary(rel: &Path, path: &Path) -> bool {
    let named = rel
        .file_name()
        .map(|n| n.to_string_lossy())
        .is_some_and(|n| n.starts_with('.') && n.ends_with(".tmp"));
    named
        && std::fs::metadata(path)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < TEMPORARY_LIFETIME))
}

fn next() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}
