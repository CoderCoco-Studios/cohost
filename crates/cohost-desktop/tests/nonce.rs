//! The raise nonce and its file (DESK-PROC-014 to -016, -019, -021).
use cohost_dashboard::embed::{LocationRefused, resolve_data_dir};
use cohost_dashboard::locations::Given;
use cohost_desktop::nonce::{RaiseNonce, nonce_path, publish};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Mutex;

/// Every path under `dir`, relative, sorted.
fn tree(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            out.push(p.strip_prefix(base).unwrap().display().to_string());
            if p.is_dir() {
                walk(base, &p, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

// @spec DESK-PROC-014
#[test]
fn the_nonce_is_32_random_bytes_as_base64url_and_each_is_new() {
    use base64::Engine;
    assert!(RaiseNonce::generate().is_ok());
    let dir = tempfile::tempdir().unwrap();
    let held = publish(Ok(dir.path().to_path_buf()), &|_| {});
    let text = std::fs::read_to_string(nonce_path(dir.path())).unwrap();
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&text)
        .expect("base64url without padding");
    assert_eq!(bytes.len(), 32);
    assert_eq!(text.len(), 43);
    assert!(held.nonce().unwrap().matches(text.as_bytes()));
}

// @spec DESK-PROC-014
#[test]
fn the_file_is_app_raise_nonce_with_mode_0600_in_a_directory_made_with_mode_0700_and_nothing_else_is_written()
 {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("other"), "kept").unwrap();
    let before = tree(dir.path());
    let held = publish(Ok(data.clone()), &|_| {});
    assert!(held.nonce().is_some());
    assert_eq!(nonce_path(&data), data.join("app").join("raise-nonce"));
    assert_eq!(mode(&data.join("app")), 0o700);
    assert_eq!(mode(&data.join("app/raise-nonce")), 0o600);
    // The file and its directory are the only additions: the temporary file is gone.
    let mut want = before;
    want.extend(["data/app".to_string(), "data/app/raise-nonce".to_string()]);
    want.sort();
    assert_eq!(tree(dir.path()), want);
    assert_eq!(std::fs::read_to_string(data.join("other")).unwrap(), "kept");
}

// @spec DESK-PROC-014
#[test]
fn a_missing_data_directory_is_made_and_a_stale_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("a/b/data");
    // What the default mode of a made directory is under this process's umask.
    let reference = dir.path().join("reference");
    std::fs::create_dir(&reference).unwrap();
    let first = publish(Ok(data.clone()), &|_| {});
    let one = std::fs::read_to_string(nonce_path(&data)).unwrap();
    assert!(first.nonce().unwrap().matches(one.as_bytes()));
    // A stale file with another mode and other content.
    std::fs::write(nonce_path(&data), "stale").unwrap();
    std::fs::set_permissions(nonce_path(&data), std::fs::Permissions::from_mode(0o644)).unwrap();
    let second = publish(Ok(data.clone()), &|_| {});
    let two = std::fs::read_to_string(nonce_path(&data)).unwrap();
    assert!(second.nonce().unwrap().matches(two.as_bytes()));
    assert_ne!(one, two);
    assert_eq!(mode(&nonce_path(&data)), 0o600);
    // Only `app/` is made restrictive; the data directory and its ancestors take the default mode, as the store makes them.
    assert_eq!(mode(&data.join("app")), 0o700);
    assert_eq!(mode(&data), mode(&reference));
    assert_eq!(mode(&dir.path().join("a/b")), mode(&reference));
}

// @spec DESK-PROC-015
#[test]
fn a_file_that_cannot_be_written_warns_once_naming_the_file_and_the_cause_and_holds_no_nonce() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    // `app` is a file, so the directory cannot be made.
    std::fs::write(data.join("app"), "in the way").unwrap();
    let seen = Mutex::new(Vec::<String>::new());
    let held = publish(Ok(data.clone()), &|m| {
        seen.lock().unwrap().push(m.to_string())
    });
    assert!(held.nonce().is_none());
    assert!(held.path().is_none());
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].contains("raise-nonce"), "{}", seen[0]);
    assert!(
        seen[0].contains("exist") || seen[0].contains("directory") || seen[0].contains("os error"),
        "the cause: {}",
        seen[0]
    );
    // A retire of a nonce never held touches nothing.
    assert!(!held.retire().unwrap());
    assert_eq!(
        std::fs::read_to_string(data.join("app")).unwrap(),
        "in the way"
    );
}

// @spec DESK-PROC-021, DESK-PROC-019
#[test]
fn where_the_library_names_no_data_directory_the_app_warns_holds_no_nonce_and_writes_nothing() {
    // A test run whose data directory is not named: the library refuses to resolve one, so nothing is resolved from the working
    // directory or a default.
    let refused = resolve_data_dir(&Given::default());
    let Err(LocationRefused(cause)) = &refused else {
        panic!("a test run resolves no default directory");
    };
    let cwd = std::env::current_dir().unwrap();
    let before = tree(&cwd);
    let seen = Mutex::new(Vec::<String>::new());
    let held = publish(refused.clone(), &|m| {
        seen.lock().unwrap().push(m.to_string())
    });
    assert!(held.nonce().is_none());
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].contains(cause.as_str()), "{}", seen[0]);
    assert_eq!(
        tree(&cwd),
        before,
        "nothing was written to the working directory"
    );
}

// @spec DESK-PROC-016
#[test]
fn a_stop_deletes_the_file_only_while_it_holds_this_processs_nonce() {
    let dir = tempfile::tempdir().unwrap();
    let ours = publish(Ok(dir.path().to_path_buf()), &|_| {});
    assert!(nonce_path(dir.path()).exists());
    assert!(ours.retire().unwrap());
    assert!(!nonce_path(dir.path()).exists());
    // The file is gone already: nothing to delete, no error.
    assert!(!ours.retire().unwrap());

    // Another instance replaced the file: it stays.
    let first = publish(Ok(dir.path().to_path_buf()), &|_| {});
    let second = publish(Ok(dir.path().to_path_buf()), &|_| {});
    assert!(!first.retire().unwrap());
    assert!(nonce_path(dir.path()).exists());
    assert!(second.retire().unwrap());
    assert!(!nonce_path(dir.path()).exists());

    // A file that holds anything else stays.
    let third = publish(Ok(dir.path().to_path_buf()), &|_| {});
    std::fs::write(nonce_path(dir.path()), "something else").unwrap();
    assert!(!third.retire().unwrap());
    assert_eq!(
        std::fs::read_to_string(nonce_path(dir.path())).unwrap(),
        "something else"
    );
}

// @spec DESK-PROC-014, DESK-PROC-015, DESK-PROC-021
#[test]
fn the_nonce_is_in_no_debug_output_and_no_warning() {
    let dir = tempfile::tempdir().unwrap();
    let held = publish(Ok(dir.path().to_path_buf()), &|_| {});
    let text = std::fs::read_to_string(nonce_path(dir.path())).unwrap();
    let nonce = held.nonce().unwrap();
    for shown in [
        format!("{nonce:?}"),
        format!("{nonce:#?}"),
        format!("{held:?}"),
        format!("{held:#?}"),
        format!("{:?}", Some(nonce)),
    ] {
        assert!(!shown.contains(&text), "{shown}");
        assert!(!shown.contains(&text[..12]), "{shown}");
    }
    // A warning for a file that cannot be replaced (a directory is in its place) does not carry the nonce either.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(nonce_path(dir.path())).unwrap();
    let seen = Mutex::new(Vec::<String>::new());
    let held = publish(Ok(dir.path().to_path_buf()), &|m| {
        seen.lock().unwrap().push(m.to_string())
    });
    assert!(held.nonce().is_none());
    assert_eq!(seen.into_inner().unwrap().len(), 1);
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}
