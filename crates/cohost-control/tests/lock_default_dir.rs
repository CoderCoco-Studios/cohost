//! The lifecycle lock's default directory (CTRL-LOCK-001). The working directory is process-wide state, so this is a test binary
//! of its own with a single test.
use cohost_control::lock::{Acquire, LifecycleLock, LockOptions};

// @spec CTRL-LOCK-001
#[test]
fn the_default_lock_file_is_under_the_workspace_root_whatever_the_working_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
    let sub = root.join("services").join("dashboard");
    std::fs::create_dir_all(&sub).unwrap();
    std::env::set_current_dir(&sub).unwrap();

    let lock = LifecycleLock::new(LockOptions {
        by: "dashboard".into(),
        dir: None,
        pid: Some(4242),
        alive: None,
        now: Some(Box::new(|| 1700)),
    });
    let file = root.join("data").join("control.lock");
    assert_eq!(lock.file(), file);
    let Acquire::Acquired(guard) = lock.try_acquire("launch").unwrap() else {
        panic!("a free lock must be acquired");
    };
    assert!(file.exists());
    assert!(
        !sub.join("data").exists(),
        "no data directory is created under the working directory"
    );
    guard.release();
    assert!(!file.exists());
}
