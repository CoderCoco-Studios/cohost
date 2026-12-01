//! The master key file and the encryption of a value (STORE-KEY-001 to STORE-KEY-006).
use cohost_store::keys::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const KEY: Key = {
    let mut k = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        k[i] = i as u8;
        i += 1;
    }
    k
};

fn private_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

// @spec STORE-KEY-001
#[test]
fn a_key_is_one_prefixed_base64url_line_and_parses_back() {
    let text = format_key(&KEY);
    assert_eq!(
        text,
        "cohost-key-1:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
    );
    assert_eq!(parse_key(&text), Some(KEY));
    assert_eq!(
        parse_key(&format!("  {text}\n")),
        Some(KEY),
        "surrounding whitespace is trimmed"
    );
}

// @spec STORE-KEY-001
#[test]
fn text_that_is_not_a_key_does_not_parse() {
    for bad in [
        "",
        "cohost-key-1:",
        "cohost-key-2:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8",
        "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8",
        "cohost-key-1:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=",
        "cohost-key-1:AAEC",
        "cohost-key-1:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8A",
        "cohost-key-1:AA+CAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8",
    ] {
        assert_eq!(parse_key(bad), None, "{bad:?}");
    }
}

// @spec STORE-KEY-004
#[test]
fn the_key_id_is_the_first_sixteen_hex_digits_of_the_keyed_label_hash() {
    assert_eq!(key_id(&KEY), "6cae8caba82e384f");
}

// @spec STORE-KEY-005
#[test]
fn a_mode_with_any_group_or_other_bit_is_loose_unless_the_filesystem_reports_everything() {
    assert!(!loose_mode(0o100600));
    assert!(loose_mode(0o100640));
    assert!(loose_mode(0o100604));
    assert!(
        !loose_mode(0o100777),
        "a drvfs checkout reports 0777 for every file, so modes mean nothing there"
    );
    assert!(writable_by_others(0o040770));
    assert!(writable_by_others(0o040707));
    assert!(!writable_by_others(0o040755));
}

// @spec STORE-KEY-006
#[test]
fn a_value_seals_and_opens_with_a_new_nonce_each_time() {
    let aad = aad_of("store1", "secrets", "llm.claude.api_key");
    assert_eq!(aad, b"cohost/v1|store1|secrets|llm.claude.api_key");
    let a = seal(&KEY, &aad, b"sk-secret").unwrap();
    let b = seal(&KEY, &aad, b"sk-secret").unwrap();
    assert_ne!(a.nonce, b.nonce);
    assert_eq!(a.nonce.len(), 12);
    assert_eq!(a.tag.len(), 16);
    assert_eq!(open(&KEY, &aad, &a).as_deref(), Some(&b"sk-secret"[..]));
    assert!(!String::from_utf8_lossy(&a.ciphertext).contains("sk-secret"));
}

// @spec STORE-KEY-006
#[test]
fn a_value_fails_to_open_under_another_key_another_row_or_a_changed_byte() {
    let aad = aad_of("store1", "secrets", "a");
    let sealed = seal(&KEY, &aad, b"value").unwrap();
    let other = [9u8; 32];
    assert!(open(&other, &aad, &sealed).is_none(), "another key");
    assert!(
        open(&KEY, &aad_of("store1", "secrets", "b"), &sealed).is_none(),
        "another row"
    );
    assert!(
        open(&KEY, &aad_of("store2", "secrets", "a"), &sealed).is_none(),
        "another store"
    );
    assert!(
        open(&KEY, &aad_of("store1", "keys", "a"), &sealed).is_none(),
        "another table"
    );
    let mut tampered = sealed.clone();
    tampered.ciphertext[0] ^= 1;
    assert!(
        open(&KEY, &aad, &tampered).is_none(),
        "a changed ciphertext byte"
    );
    let mut tag = sealed.clone();
    tag.tag[0] ^= 1;
    assert!(open(&KEY, &aad, &tag).is_none(), "a changed tag byte");
}

// @spec STORE-KEY-001
#[test]
fn the_key_file_is_under_the_homes_dot_config_and_the_test_environment_names_its_own_with_no_default()
 {
    let home = Path::new("/home/owner");
    assert_eq!(
        key_file_path(false, Some("/ignored"), home).unwrap(),
        Path::new("/home/owner/.config/cohost/master.key")
    );
    assert_eq!(
        key_file_path(true, Some("/tmp/t/master.key"), home).unwrap(),
        Path::new("/tmp/t/master.key")
    );
    let err = key_file_path(true, None, home).unwrap_err();
    assert_eq!(err.kind, "usage");
    assert!(err.message.contains("COHOST_KEY_FILE"), "{}", err.message);
    assert!(key_file_path(true, Some(""), home).is_err());
}

// @spec STORE-KEY-002
#[test]
fn a_missing_key_file_reads_as_none_and_creating_it_makes_the_directory_private_and_the_file_whole()
{
    let root = private_dir();
    let file = root.path().join("cfg/cohost/master.key");
    assert_eq!(read_key_file(&file).unwrap(), None);
    let (key, created) = create_key_file(&file).unwrap();
    assert!(created);
    assert_eq!(
        fs::metadata(file.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("{}\n", format_key(&key))
    );
    assert_eq!(read_key_file(&file).unwrap(), Some(key));
    let leftovers: Vec<_> = fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        leftovers.len(),
        1,
        "no temporary file is left: {leftovers:?}"
    );
}

// @spec STORE-KEY-002
#[test]
fn creating_a_key_file_that_already_exists_reads_the_existing_key() {
    let root = private_dir();
    let file = root.path().join("master.key");
    let (first, created) = create_key_file(&file).unwrap();
    assert!(created);
    let (second, created_again) = create_key_file(&file).unwrap();
    assert!(!created_again);
    assert_eq!(first, second);
    assert!(
        !link_key_file(&file, &[1u8; 32]).unwrap(),
        "the file is never replaced"
    );
    assert_eq!(read_key_file(&file).unwrap(), Some(first));
}

// @spec STORE-KEY-002
#[test]
fn programs_creating_the_key_at_once_end_with_one_key() {
    let root = private_dir();
    let file = root.path().join("master.key");
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let f = file.clone();
            std::thread::spawn(move || create_key_file(&f).unwrap())
        })
        .collect();
    let results: Vec<(Key, bool)> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|(_, created)| *created).count(),
        1,
        "exactly one program made it"
    );
    assert!(
        results.iter().all(|(k, _)| *k == results[0].0),
        "every program holds the winner's key"
    );
}

// @spec STORE-KEY-005
#[test]
fn a_key_file_others_can_read_and_a_malformed_one_are_refused() {
    let root = private_dir();
    let file = root.path().join("master.key");
    fs::write(&file, format!("{}\n", format_key(&KEY))).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let err = read_key_file(&file).unwrap_err();
    assert_eq!(err.kind, "key-mode");
    assert!(
        err.message.contains("chmod 600") && err.message.contains(file.to_str().unwrap()),
        "{}",
        err.message
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(read_key_file(&file).unwrap(), Some(KEY));
    fs::write(&file, "not a key\n").unwrap();
    let err = read_key_file(&file).unwrap_err();
    assert_eq!(err.kind, "key-wrong");
    assert!(
        !err.message.contains("not a key"),
        "the message never quotes the file"
    );
}

// @spec STORE-KEY-005
#[test]
fn a_key_directory_others_can_write_is_refused_and_a_missing_one_is_not() {
    let root = private_dir();
    check_private_dir(&root.path().join("missing"), "key").unwrap();
    check_private_dir(root.path(), "key").unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o770)).unwrap();
    let err = check_private_dir(root.path(), "key").unwrap_err();
    assert_eq!(err.kind, "key-mode");
    assert!(err.message.contains("chmod 700"), "{}", err.message);
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
}

// @spec STORE-KEY-009
#[test]
fn two_key_files_moved_aside_in_the_same_second_both_survive_and_the_later_takes_the_next_name() {
    use cohost_store::keys::keep_key_file_at;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("master.key");
    std::fs::write(&file, "one").unwrap();
    let a = keep_key_file_at(&file, "discarded", 1_795_000_000).unwrap();
    // A moved-aside key file is removed from its place, so the kept name is the only link left to it.
    std::fs::remove_file(&file).unwrap();
    std::fs::write(&file, "two").unwrap();
    let b = keep_key_file_at(&file, "discarded", 1_795_000_000).unwrap();
    assert_ne!(a, b);
    assert!(
        b.to_string_lossy().ends_with("1Z") || b.to_string_lossy().contains("discarded-"),
        "{b:?}"
    );
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "two");
}
