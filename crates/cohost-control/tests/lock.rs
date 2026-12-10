//! The lifecycle lock (CTRL-LOCK-001 to 003, CTRL-LOCK-005). Ported from `lock.test.ts`.
use cohost_control::lock::{Acquire, LifecycleLock, LockOptions};
use serde_json::{Value, json};
use std::path::PathBuf;

fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("sub").join("data");
    let file = dir.join("control.lock");
    (root, dir, file)
}

fn opts(by: &str, dir: &std::path::Path, pid: u32) -> LockOptions {
    LockOptions {
        by: by.into(),
        dir: Some(dir.to_path_buf()),
        pid: Some(pid),
        alive: None,
        now: Some(Box::new(|| 1700)),
    }
}

fn read(file: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn guard(a: Acquire) -> cohost_control::lock::LockGuard {
    match a {
        Acquire::Acquired(g) => g,
        Acquire::Busy { detail, .. } => panic!("busy: {detail}"),
    }
}

// @spec CTRL-LOCK-001
#[test]
fn acquiring_creates_the_lock_file_with_its_holder_and_release_removes_it_once() {
    let (_r, dir, file) = dirs();
    let lock = LifecycleLock::new(opts("dashboard", &dir, 4242));
    let g = guard(lock.try_acquire("launch").unwrap());
    assert_eq!(
        read(&file),
        json!({"pid": 4242, "by": "dashboard", "action": "launch", "startedAt": 1700})
    );
    g.release();
    g.release();
    assert!(!file.exists());
}

// @spec CTRL-LOCK-001
#[test]
fn dropping_the_guard_releases_the_lock() {
    let (_r, dir, file) = dirs();
    let lock = LifecycleLock::new(opts("dashboard", &dir, 1));
    {
        let _g = guard(lock.try_acquire("launch").unwrap());
        assert!(file.exists());
    }
    assert!(!file.exists());
}

// @spec CTRL-LOCK-001
#[test]
fn release_leaves_a_file_that_now_names_another_holder() {
    let (_r, dir, file) = dirs();
    let g = guard(
        LifecycleLock::new(opts("dashboard", &dir, 1))
            .try_acquire("launch")
            .unwrap(),
    );
    std::fs::write(
        &file,
        json!({"pid": 2, "by": "cohostctl", "action": "stop-all", "startedAt": 5}).to_string(),
    )
    .unwrap();
    g.release();
    assert!(file.exists());
}

// @spec CTRL-LOCK-002
#[test]
fn a_live_holder_refuses_the_second_action_naming_it_and_leaves_the_file_alone() {
    let (_r, dir, file) = dirs();
    let mut first = opts("cohostctl", &dir, 77);
    first.alive = Some(Box::new(|_| true));
    let _g = guard(LifecycleLock::new(first).try_acquire("stop-all").unwrap());
    let before = std::fs::read_to_string(&file).unwrap();
    let mut second = opts("dashboard", &dir, 88);
    second.alive = Some(Box::new(|_| true));
    match LifecycleLock::new(second).try_acquire("launch").unwrap() {
        Acquire::Busy { holder, detail } => {
            assert_eq!(detail, "busy: stop-all held by cohostctl (pid 77)");
            assert_eq!(holder.pid, 77);
        }
        Acquire::Acquired(_) => panic!("acquired a held lock"),
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

// @spec CTRL-LOCK-002
#[test]
fn the_default_liveness_check_treats_a_running_process_as_live() {
    let (_r, dir, _f) = dirs();
    let own = LockOptions {
        by: "cohostctl".into(),
        dir: Some(dir.clone()),
        pid: None,
        alive: None,
        now: None,
    };
    let _g = guard(LifecycleLock::new(own).try_acquire("launch").unwrap());
    let other = LockOptions {
        by: "dashboard".into(),
        dir: Some(dir),
        pid: None,
        alive: None,
        now: None,
    };
    assert!(matches!(
        LifecycleLock::new(other).try_acquire("stop-all").unwrap(),
        Acquire::Busy { .. }
    ));
}

// @spec CTRL-LOCK-003
#[test]
fn a_file_whose_process_is_gone_or_that_does_not_parse_is_replaced() {
    let (_r, dir, file) = dirs();
    std::mem::forget(guard(
        LifecycleLock::new(opts("cohostctl", &dir, 9))
            .try_acquire("launch")
            .unwrap(),
    ));
    let mut dead = opts("dashboard", &dir, 10);
    dead.alive = Some(Box::new(|_| false));
    let g = guard(LifecycleLock::new(dead).try_acquire("stop-all").unwrap());
    assert_eq!(read(&file)["pid"], 10);
    g.release();
    for junk in [
        "{not json",
        "{\"pid\": 0, \"by\": \"x\", \"action\": \"y\", \"startedAt\": 1}",
        "[]",
        "",
    ] {
        std::fs::write(&file, junk).unwrap();
        let mut live = opts("dashboard", &dir, 11);
        live.alive = Some(Box::new(|_| true));
        let g = guard(LifecycleLock::new(live).try_acquire("launch").unwrap());
        assert_eq!(read(&file)["pid"], 11, "{junk:?}");
        g.release();
    }
}

// @spec CTRL-LOCK-001, CTRL-LOCK-005
#[test]
fn two_acquirers_racing_for_a_free_lock_get_exactly_one() {
    let (_r, dir, _f) = dirs();
    let winners = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let guards = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let dir = dir.clone();
            let (winners, guards) = (winners.clone(), guards.clone());
            std::thread::spawn(move || {
                let mut o = opts("dashboard", &dir, 1000 + i);
                o.alive = Some(Box::new(|_| true));
                if let Acquire::Acquired(g) = LifecycleLock::new(o).try_acquire("launch").unwrap() {
                    winners.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    guards.lock().unwrap().push(g);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(winners.load(std::sync::atomic::Ordering::SeqCst), 1);
}

// @spec CTRL-LOCK-003
#[test]
fn a_pid_that_names_no_process_counts_as_gone_whatever_its_value() {
    let (_r, dir, file) = dirs();
    std::fs::create_dir_all(&dir).unwrap();
    for pid in [4_294_967_295u64, 2_147_483_648, 0] {
        std::fs::write(
            &file,
            json!({"pid": pid, "by": "x", "action": "y", "startedAt": 1}).to_string(),
        )
        .unwrap();
        let g = guard(
            LifecycleLock::new(opts("cohostctl", &dir, 4242))
                .try_acquire("launch")
                .unwrap(),
        );
        assert_eq!(
            read(&file)["pid"],
            4242,
            "a lock file naming pid {pid} must be taken over"
        );
        g.release();
    }
}

// @spec CTRL-LOCK-001
#[test]
fn a_lock_that_cannot_be_taken_keeps_its_failing_step_its_path_and_its_io_error_beside_the_text_try_acquire_returns()
 {
    use cohost_control::lock::LockStep;
    let (_r, dir, _file) = dirs();
    let blocker = dir.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(blocker.parent().unwrap()).unwrap();
    std::fs::write(&blocker, "a file").unwrap();
    let lock = LifecycleLock::new(opts("dashboard", &dir, 4242));
    let Err(e) = lock.try_acquire_detailed("launch") else {
        panic!("a directory below a file cannot be made");
    };
    assert_eq!(e.step, LockStep::CreateDir);
    assert_eq!(e.path, dir);
    assert_eq!(
        e.source.as_ref().unwrap().raw_os_error(),
        Some(libc::ENOTDIR)
    );
    let Err(text) = lock.try_acquire("launch") else {
        panic!("the same failure");
    };
    assert_eq!(text, e.to_string());
    assert_eq!(
        text,
        format!("cannot create {}: {}", dir.display(), e.source.unwrap())
    );
}
