//! The avatar model store: the names, the head judge and the metadata, the listing and its cache, the temporary file and the commit
//! (DASH-AV-MDL-001 to -003, -011 to -014, -018, -020, -022, -026, -028, -031). Ported from `services/dashboard/test/models.test.ts`,
//! and held to what the Node store makes of a generated corpus by the golden file `golden/models.mts` writes (DSRV-RTE-078, -079, -081,
//! -082). Every test builds its folder in a temporary directory; no test names a path of the repository or of the developer's machine.
use cohost_dashboard::events::{Json, Text};
use cohost_dashboard::models::{
    Commit, Head, HeadVerdict, JSON_CHUNK_MAX, MODEL_MAX_COUNT, MODEL_MAX_TOTAL_BYTES,
    MODEL_NAME_MAX, ModelLimits, ModelStore, derived_name, judge_head, model_name_ok, models_dir,
    same_model,
};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

// ------------------------------------------------------------------------------------------------------------------ fixtures

/// A glTF binary: the header and a JSON chunk padded with spaces to a multiple of 4, and a BIN chunk of `bin` zero bytes when given.
fn glb(json: &str, bin: Option<usize>) -> Vec<u8> {
    let mut body = json.as_bytes().to_vec();
    while !body.len().is_multiple_of(4) {
        body.push(b' ');
    }
    let mut rest = Vec::new();
    rest.extend((body.len() as u32).to_le_bytes());
    rest.extend(0x4e4f534au32.to_le_bytes());
    rest.extend(&body);
    if let Some(n) = bin {
        rest.extend((n as u32).to_le_bytes());
        rest.extend(0x004e4942u32.to_le_bytes());
        rest.extend(vec![0u8; n]);
    }
    let mut out = Vec::new();
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + rest.len()) as u32).to_le_bytes());
    out.extend(rest);
    out
}

const V1: &str = r#"{"asset":{"version":"2.0"},"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"specVersion":"1.0","meta":{"name":"Aiko"}}}}"#;

fn model() -> Vec<u8> {
    glb(V1, Some(64))
}

fn put(dir: &Path, name: &str, bytes: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
}

fn names(store: &ModelStore) -> Vec<String> {
    store
        .stored()
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect()
}

fn golden() -> Json {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/models-cases.json");
    Json::parse(&std::fs::read_to_string(path).expect("the golden file is committed"))
        .expect("the golden file is JSON")
}

fn array<'a>(j: &'a Json, key: &str) -> &'a [Json] {
    match j.get(key) {
        Some(Json::Arr(a)) => a,
        _ => panic!("the golden file has no list {key}"),
    }
}

fn text<'a>(j: &'a Json, key: &str) -> &'a Text {
    match j.get(key) {
        Some(Json::Str(t)) => t,
        _ => panic!("no text {key}"),
    }
}

fn unhex(h: &str) -> Vec<u8> {
    (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect()
}

const DEEP: &str = "the JSON chunk does not parse";

// ------------------------------------------------------------------------------------------------------------------ the golden corpus

// @spec DSRV-RTE-079, DSRV-RTE-082, DASH-AV-MDL-012, DASH-AV-MDL-024, DASH-AV-MDL-025, DASH-AV-MDL-026
#[test]
fn the_head_judge_gives_for_every_case_of_the_corpus_the_verdict_the_node_judge_recorded() {
    let g = golden();
    let cases = array(&g, "heads");
    assert!(
        cases.len() > 100,
        "the corpus is not empty: {}",
        cases.len()
    );
    let mut bad = Vec::new();
    for c in cases {
        let name = text(c, "name").as_str().unwrap().to_string();
        let bytes = unhex(text(c, "hex").as_str().unwrap());
        let got = judge_head(&bytes).to_json();
        let want = if matches!(c.get("deep"), Some(Json::Bool(true))) {
            // Nested deeper than the crate's JSON reader goes (DSRV-RTE-078): Node's verdict passes the head, the crate's refuses it.
            assert!(
                matches!(
                    c.get("head").and_then(|h| h.get("ok")),
                    Some(Json::Bool(true))
                ),
                "{name}: Node reads the deep JSON"
            );
            Json::Obj(vec![(Text::from("error"), Json::Str(Text::from(DEEP)))])
        } else {
            c.get("head").unwrap().clone()
        };
        if got != want {
            bad.push(format!(
                "{name}\n   node: {}\n   rust: {}",
                want.stringify(),
                got.stringify()
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} cases differ; the first:\n{}",
        bad.len(),
        cases.len(),
        bad.iter().take(3).cloned().collect::<Vec<_>>().join("\n")
    );
}

// @spec DSRV-RTE-079, DASH-AV-MDL-011, DASH-AV-MDL-012, DASH-AV-MDL-013, DASH-AV-MDL-014
#[test]
fn the_listing_of_a_file_holding_each_case_gives_the_entry_the_node_store_recorded() {
    let g = golden();
    let cases = array(&g, "heads");
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("models");
    std::fs::create_dir_all(&dir).unwrap();
    for (i, c) in cases.iter().enumerate() {
        std::fs::write(
            dir.join(format!("c{i:04}.vrm")),
            unhex(text(c, "hex").as_str().unwrap()),
        )
        .unwrap();
    }
    let by: HashMap<String, _> = ModelStore::new(dir)
        .stored()
        .unwrap()
        .into_iter()
        .map(|s| (s.name.clone(), s))
        .collect();
    let mut bad = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let name = text(c, "name").as_str().unwrap().to_string();
        let entry = &by[&format!("c{i:04}.vrm")];
        let got = match &entry.head {
            Head::Meta(m) => Json::Obj(vec![(Text::from("meta"), m.to_json())]),
            Head::Error(e) => Json::Obj(vec![(Text::from("error"), Json::Str(e.clone()))]),
        };
        let want = if matches!(c.get("deep"), Some(Json::Bool(true))) {
            Json::Obj(vec![(Text::from("error"), Json::Str(Text::from(DEEP)))])
        } else {
            c.get("listed").unwrap().clone()
        };
        if got != want {
            bad.push(format!(
                "{name}\n   node: {}\n   rust: {}",
                want.stringify(),
                got.stringify()
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} entries differ; the first:\n{}",
        bad.len(),
        cases.len(),
        bad.iter().take(3).cloned().collect::<Vec<_>>().join("\n")
    );
    assert_eq!(by.len(), cases.len(), "every case is listed");
}

// @spec DSRV-RTE-078
#[test]
fn a_json_chunk_nested_more_than_512_levels_is_refused_where_node_reads_it_and_512_levels_are_read()
{
    let g = golden();
    let mut deep = 0;
    for c in array(&g, "heads") {
        let name = text(c, "name").as_str().unwrap();
        if let Some(Json::Bool(true)) = c.get("deep") {
            deep += 1;
            let bytes = unhex(text(c, "hex").as_str().unwrap());
            assert!(
                matches!(judge_head(&bytes), HeadVerdict::Error(e) if e.is(DEEP)),
                "{name}"
            );
        }
    }
    assert_eq!(
        deep, 3,
        "the corpus holds the 513 and 600 levels of arrays and 513 levels of objects"
    );
    let nested = |levels: usize| {
        glb(
            &format!(
                r#"{{"extensionsUsed":["VRMC_vrm"],"extensions":{{"VRMC_vrm":{{}}}},"junk":{}{}}}"#,
                "[".repeat(levels - 1),
                "]".repeat(levels - 1)
            ),
            None,
        )
    };
    assert!(
        matches!(judge_head(&nested(512)), HeadVerdict::Ok { .. }),
        "512 levels, the object holding them the first"
    );
    assert!(matches!(judge_head(&nested(513)), HeadVerdict::Error(e) if e.is(DEEP)));
}

// @spec DSRV-RTE-081, DASH-AV-MDL-018
#[test]
fn the_derived_name_of_every_upload_name_of_the_corpus_is_the_one_the_node_store_derives() {
    let g = golden();
    let names = array(&g, "names");
    assert!(names.len() > 90);
    let mut bad = Vec::new();
    for n in names {
        let (input, output) = (
            text(n, "input").as_str().unwrap(),
            text(n, "output").as_str().unwrap(),
        );
        let got = derived_name(input);
        if got != output {
            bad.push(format!("{input:?}: node {output:?}, rust {got:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} names differ: {}",
        bad.len(),
        bad.join("; ")
    );
}

// @spec DSRV-RTE-081, DASH-AV-MDL-018
#[test]
fn a_derived_name_takes_the_last_segment_normalises_cuts_the_stem_and_never_leaves_the_grammar() {
    assert_eq!(derived_name("C:\\a\\b/Hana.VRM"), "Hana.vrm");
    assert_eq!(
        derived_name("e\u{301}.vrm"),
        "model.vrm",
        "NFC makes one character of two, which is replaced as one"
    );
    assert_eq!(derived_name("xe\u{301}"), "x_.vrm");
    assert_eq!(
        derived_name("a\u{1F600}b"),
        "a__b.vrm",
        "a character outside the BMP is two code units, each replaced"
    );
    assert_eq!(
        derived_name("\u{1F600}\u{1F600}x.vrm"),
        "x.vrm",
        "leading characters outside the grammar are removed"
    );
    assert_eq!(derived_name(""), "model.vrm");
    assert_eq!(derived_name(".vrm"), "model.vrm");
    assert_eq!(
        derived_name("x.vrm.vrm"),
        "x.vrm.vrm",
        "only the last extension is removed"
    );
    assert_eq!(
        derived_name(&"a".repeat(100)),
        format!("{}.vrm", "a".repeat(76))
    );
    assert_eq!(
        derived_name(&format!("{}\u{1F600}", "a".repeat(75))),
        format!("{}_.vrm", "a".repeat(75)),
        "the cut is at 76 characters of the replaced stem"
    );
    for q in [
        "Aiko.vrm",
        "a/b",
        "日本語",
        "x\ty",
        &"é".repeat(200),
        "\u{1F600}",
    ] {
        let d = derived_name(q);
        assert!(model_name_ok(&d), "{q:?} gives {d:?}");
    }
}

// ------------------------------------------------------------------------------------------------------------------ the grammar

// @spec DASH-AV-MDL-002, DASH-AV-MDL-003
#[test]
fn the_grammar_takes_ascii_names_of_at_most_80_characters_that_start_alphanumeric_and_end_in_a_lower_case_vrm()
 {
    for ok in [
        "Aiko.vrm",
        "a b.vrm",
        "1.vrm",
        "A_b-c.d.vrm",
        &format!("{}.vrm", "x".repeat(76)),
    ] {
        assert!(model_name_ok(ok), "{ok}");
    }
    for bad in [
        "",
        ".vrm",
        "a.VRM",
        "a.Vrm",
        "a.vrm ",
        "a.vrmx",
        "-a.vrm",
        " a.vrm",
        ".hidden.vrm",
        "bad name!.vrm",
        "é.vrm",
        "a/b.vrm",
        "a\\b.vrm",
        "noext",
        "a.vrm\n",
        &format!("{}.vrm", "x".repeat(77)),
    ] {
        assert!(!model_name_ok(bad), "{bad:?}");
    }
    assert_eq!(MODEL_NAME_MAX, 80);
    assert!(
        same_model("Aiko.vrm", "AIKO.vrm")
            && same_model("aiko.vrm", "Aiko.VRM")
            && !same_model("a.vrm", "b.vrm")
    );
}

// @spec DASH-AV-MDL-001, DASH-AV-MDL-002, DASH-AV-MDL-003
#[test]
fn only_grammar_valid_regular_files_are_listed_a_link_a_directory_a_bad_name_never_are() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    put(&outside, "secret.vrm", &model());
    let dir = models_dir(tmp.path());
    for (n, b) in [
        ("Aiko.vrm", model()),
        ("bad name!.vrm", model()),
        ("noext", model()),
        (".hidden.vrm", model()),
        ("UPPER.VRM", model()),
        (&format!("{}.vrm", "x".repeat(78)), model()),
    ] {
        put(&dir, n, &b);
    }
    symlink(outside.join("secret.vrm"), dir.join("link.vrm")).unwrap();
    symlink(dir.join("Aiko.vrm"), dir.join("alias.vrm")).unwrap();
    std::fs::create_dir(dir.join("dir.vrm")).unwrap();
    assert!(dir.ends_with("dashboard/avatar-models"));
    assert_eq!(
        names(&ModelStore::new(dir)),
        ["Aiko.vrm"],
        "a name over 80 characters, a link, a directory and the rest are absent"
    );
}

// @spec DASH-AV-MDL-003
#[test]
fn the_listing_is_sorted_by_name_without_regard_to_ascii_case_then_by_the_name_itself() {
    let tmp = tempfile::tempdir().unwrap();
    for n in [
        "b.vrm", "A.vrm", "a.vrm", "B.vrm", "c.vrm", "1.vrm", "_x.vrm",
    ] {
        put(tmp.path(), n, &model());
    }
    // `_x.vrm` starts with a character the grammar refuses, so it is not listed at all.
    assert_eq!(
        names(&ModelStore::new(tmp.path().into())),
        ["1.vrm", "A.vrm", "a.vrm", "B.vrm", "b.vrm", "c.vrm"]
    );
}

// @spec DASH-AV-MDL-002, DASH-AV-MDL-014
#[test]
fn a_fifo_in_the_folder_is_neither_listed_nor_opened_and_the_listing_returns() {
    let tmp = tempfile::tempdir().unwrap();
    put(tmp.path(), "Ok.vrm", &model());
    let fifo = std::ffi::CString::new(tmp.path().join("Pipe.vrm").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    // A read of the pipe would block for ever: this returns only if nothing opened it for reading.
    assert_eq!(names(&ModelStore::new(tmp.path().into())), ["Ok.vrm"]);
}

// ------------------------------------------------------------------------------------------------------------------ the listing's entries

// @spec DASH-AV-MDL-004, DASH-AV-MDL-011
#[test]
fn an_entry_carries_its_size_its_modification_time_in_milliseconds_and_the_version_made_of_both_in_hex()
 {
    let tmp = tempfile::tempdir().unwrap();
    let bytes = model();
    put(tmp.path(), "Aiko.vrm", &bytes);
    let f = File::options()
        .write(true)
        .open(tmp.path().join("Aiko.vrm"))
        .unwrap();
    f.set_modified(UNIX_EPOCH + Duration::new(1_700_000_000, 123_900_000))
        .unwrap();
    let e = ModelStore::new(tmp.path().into())
        .stored()
        .unwrap()
        .remove(0);
    assert_eq!(
        (e.bytes, e.modified),
        (bytes.len() as u64, 1_700_000_000_123),
        "milliseconds, rounded down"
    );
    assert_eq!(
        e.version,
        format!("{:x}-{:x}", bytes.len(), 1_700_000_000_123i64)
    );
    assert_eq!(e.path, tmp.path().join("Aiko.vrm"));
    // Before 1970 the milliseconds are negative, as `Number.prototype.toString(16)` writes them.
    f.set_modified(UNIX_EPOCH - Duration::new(1, 500_000_000))
        .unwrap();
    let e = ModelStore::new(tmp.path().into())
        .stored()
        .unwrap()
        .remove(0);
    assert_eq!(e.modified, -1500);
    assert_eq!(e.version, format!("{:x}--5dc", bytes.len()));
}

// @spec DASH-AV-MDL-012, DASH-AV-MDL-014
#[test]
fn a_file_is_listed_with_an_error_when_its_head_fails_the_upload_checks_and_with_its_metadata_when_it_passes()
 {
    let tmp = tempfile::tempdir().unwrap();
    let bad: [(&str, Vec<u8>, &str); 5] = [
        (
            "Png.vrm",
            b"\x89PNG\r\n\x1a\n0000000000000000".to_vec(),
            "not a glTF binary: the magic is not glTF",
        ),
        (
            "Short.vrm",
            b"glTF".to_vec(),
            "the file ends inside its glTF head",
        ),
        (
            "Plain.vrm",
            glb(r#"{"asset":{}}"#, None),
            "no VRMC_vrm or VRM extension is listed in extensionsUsed with its object present",
        ),
        (
            "Needs.vrm",
            glb(
                r#"{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":["KHR_draco_mesh_compression"]}"#,
                None,
            ),
            "extensionsRequired names KHR_draco_mesh_compression, which the renderer does not load",
        ),
        (
            "File.vrm",
            glb(
                r#"{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"buffers":[{"uri":"a.bin"}]}"#,
                None,
            ),
            "a buffer refers to a file outside the model",
        ),
    ];
    for (n, b, _) in &bad {
        put(tmp.path(), n, b);
    }
    put(tmp.path(), "Good.vrm", &model());
    let store = ModelStore::new(tmp.path().into());
    let list = store.stored().unwrap();
    for (n, _, why) in &bad {
        let e = list.iter().find(|s| s.name == *n).unwrap();
        assert!(
            matches!(&e.head, Head::Error(t) if t.is(why)),
            "{n}: {:?}",
            e.head
        );
    }
    let good = list.iter().find(|s| s.name == "Good.vrm").unwrap();
    assert!(matches!(&good.head, Head::Meta(m) if m.vrm == "1" && m.title.is("Aiko")));
    let loadable: Vec<String> = store
        .loadable()
        .unwrap()
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert_eq!(
        loadable,
        ["Good.vrm"],
        "only a model listed without an error loads"
    );
    assert_eq!(store.loadable().unwrap()[0].version, good.version);
}

// @spec DASH-AV-MDL-012
#[test]
fn a_json_chunk_over_16_mib_is_an_error_and_the_geometry_is_never_read() {
    assert_eq!(JSON_CHUNK_MAX, 16 * 1024 * 1024);
    let tmp = tempfile::tempdir().unwrap();
    let mut head = glb(V1, None);
    head[12..16].copy_from_slice(&(JSON_CHUNK_MAX + 1).to_le_bytes());
    put(tmp.path(), "Big.vrm", &head);
    // A model with a large BIN chunk is listed from its head alone, and its metadata is the JSON chunk's.
    put(tmp.path(), "Heavy.vrm", &glb(V1, Some(8 * 1024 * 1024)));
    let list = ModelStore::new(tmp.path().into()).stored().unwrap();
    assert!(matches!(&list[0].head, Head::Error(t) if t.is("the JSON chunk is over 16 MiB")));
    assert!(matches!(&list[1].head, Head::Meta(_)));
}

// @spec DASH-AV-MDL-014
#[test]
fn a_file_the_server_cannot_read_is_listed_with_an_error_that_names_the_error_code_only() {
    if unsafe { libc::geteuid() } == 0 {
        return; // root reads a mode 000 file
    }
    let tmp = tempfile::tempdir().unwrap();
    put(tmp.path(), "Locked.vrm", &model());
    std::fs::set_permissions(
        tmp.path().join("Locked.vrm"),
        PermissionsExt::from_mode(0o000),
    )
    .unwrap();
    let e = ModelStore::new(tmp.path().into())
        .stored()
        .unwrap()
        .remove(0);
    std::fs::set_permissions(
        tmp.path().join("Locked.vrm"),
        PermissionsExt::from_mode(0o644),
    )
    .unwrap();
    match &e.head {
        Head::Error(t) => {
            assert!(t.is("the file cannot be read (EACCES)"), "{t:?}");
        }
        other => panic!("{other:?}"),
    }
}

// @spec DASH-AV-MDL-014
#[test]
fn a_head_is_checked_again_only_when_the_size_or_the_modification_time_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let a = glb(V1, Some(8));
    put(tmp.path(), "Aiko.vrm", &a);
    let set_mtime = |secs: u64| {
        File::options()
            .write(true)
            .open(tmp.path().join("Aiko.vrm"))
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    };
    set_mtime(1_700_000_000);
    let store = ModelStore::new(tmp.path().into());
    assert!(matches!(&store.stored().unwrap()[0].head, Head::Meta(_)));
    // The same size and time with other bytes: the cache answers, so the head is not read again.
    let mut broken = a.clone();
    broken[..4].copy_from_slice(b"XXXX");
    std::fs::write(tmp.path().join("Aiko.vrm"), &broken).unwrap();
    set_mtime(1_700_000_000);
    assert!(
        matches!(&store.stored().unwrap()[0].head, Head::Meta(_)),
        "keyed by name, size and modification time"
    );
    set_mtime(1_700_000_100);
    assert!(
        matches!(&store.stored().unwrap()[0].head, Head::Error(_)),
        "a new time is a new check"
    );
    // A longer file is a new check whatever its time.
    std::fs::write(tmp.path().join("Aiko.vrm"), model()).unwrap();
    set_mtime(1_700_000_100);
    assert!(
        matches!(&store.stored().unwrap()[0].head, Head::Meta(_)),
        "a new size is a new check"
    );
}

// @spec DASH-AV-MDL-013
#[test]
fn a_metadata_string_is_cut_at_500_code_points_and_the_expressions_are_sorted_by_code_unit_and_capped_at_256()
 {
    let tmp = tempfile::tempdir().unwrap();
    let emoji = "\u{1F600}";
    let json = format!(
        r#"{{"extensionsUsed":["VRMC_vrm"],"extensions":{{"VRMC_vrm":{{"meta":{{"name":"{}","authors":["{}"]}},"expressions":{{"custom":{{{}}}}}}}}}}}"#,
        emoji.repeat(600),
        "x".repeat(2000),
        (0..300)
            .map(|i| format!(r#""e{i:03}":{{}}"#))
            .collect::<Vec<_>>()
            .join(",")
    );
    put(tmp.path(), "Emoji.vrm", &glb(&json, None));
    let Head::Meta(m) = ModelStore::new(tmp.path().into())
        .stored()
        .unwrap()
        .remove(0)
        .head
    else {
        panic!()
    };
    assert_eq!(m.title.as_str().unwrap().chars().count(), 500);
    assert_eq!(m.authors[0].as_str().unwrap().len(), 500);
    assert_eq!(m.expressions.len(), 256);
    assert_eq!(m.expressions[0], Text::from("e000"));
    let sorted = glb(
        r#"{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"expressions":{"preset":{"b":{}},"custom":{"\ud83d\ude00":{},"\uffff":{},"a":{},"b":{}}}}}}"#,
        None,
    );
    let HeadVerdict::Ok { meta, .. } = judge_head(&sorted) else {
        panic!()
    };
    let got: Vec<String> = meta
        .expressions
        .iter()
        .map(|t| t.as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        got,
        ["a", "b", "\u{1F600}", "\u{ffff}"],
        "UTF-16 code unit order puts a pair before U+FFFF"
    );
}

// ------------------------------------------------------------------------------------------------------------------ the folder

// @spec DASH-AV-MDL-031
#[test]
fn the_sweep_removes_every_incoming_file_and_nothing_else_and_creates_no_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("avatar-models");
    let store = ModelStore::new(dir.clone());
    store.sweep().unwrap();
    assert!(!dir.exists(), "the sweep creates nothing");
    for n in [
        ".incoming-0123456789abcdef",
        ".incoming-",
        ".incoming-x.vrm",
    ] {
        put(&dir, n, b"partial");
    }
    put(&dir, "Keep.vrm", &model());
    put(&dir, ".incoming", b"kept: no dash");
    put(&dir, "x.incoming-1", b"kept: not a prefix");
    std::fs::create_dir(dir.join(".incoming-dir")).unwrap();
    store.sweep().unwrap();
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [".incoming", ".incoming-dir", "Keep.vrm", "x.incoming-1"],
        "a directory is not removed by an unlink"
    );
}

// @spec DASH-AV-MDL-031
#[test]
fn a_folder_that_cannot_be_read_fails_the_listing_and_the_sweep_with_the_system_error() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("not-a-folder");
    std::fs::write(&file, b"x").unwrap();
    let store = ModelStore::new(file.clone());
    let want = format!(
        "Error: ENOTDIR: not a directory, scandir '{}'",
        file.display()
    );
    for r in [store.sweep().map(|_| ()), store.stored().map(|_| ())] {
        assert_eq!(
            r.unwrap_err(),
            cohost_dashboard::routes::Fail::Error(want.clone())
        );
    }
    assert!(
        ModelStore::new(tmp.path().join("absent"))
            .stored()
            .unwrap()
            .is_empty(),
        "a folder that does not exist is an empty store"
    );
}

// @spec DASH-AV-MDL-001, DASH-AV-MDL-022
#[test]
fn a_temporary_file_is_created_exclusively_in_the_folder_which_the_first_upload_makes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = models_dir(tmp.path());
    let store = ModelStore::new(dir.clone());
    assert!(!dir.exists());
    let (mut f, path) = store.create_temp().unwrap();
    assert!(dir.is_dir(), "the folder is made at the first upload");
    let name = path.file_name().unwrap().to_str().unwrap();
    let hex = name
        .strip_prefix(".incoming-")
        .expect("the name starts with .incoming-");
    assert!(
        hex.len() == 16
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "16 lower-case hex digits: {name}"
    );
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o600, 0o600);
    assert_eq!(mode & 0o111, 0, "not executable");
    f.write_all(b"part").unwrap();
    let (_g, other) = store.create_temp().unwrap();
    assert_ne!(path, other, "two uploads never share a temporary file");
    // A name that exists is never reused: O_EXCL refuses it.
    let taken = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path);
    assert_eq!(taken.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    // The listing never shows a temporary file: its name is outside the grammar.
    assert!(names(&store).is_empty());
}

// @spec DASH-AV-MDL-028
#[test]
fn a_commit_without_replace_links_the_file_and_reports_a_name_that_exists_and_a_commit_with_replace_renames_over_it()
 {
    let tmp = tempfile::tempdir().unwrap();
    let store = ModelStore::new(tmp.path().into());
    let (mut a, tmp_a) = store.create_temp().unwrap();
    a.write_all(b"first").unwrap();
    let dest = tmp.path().join("Aiko.vrm");
    assert_eq!(store.commit(&tmp_a, &dest, false).unwrap(), Commit::Ok);
    assert_eq!(std::fs::read(&dest).unwrap(), b"first");
    assert_eq!(
        std::fs::metadata(&dest).unwrap().nlink(),
        2,
        "a hard link: the temporary file stays for its owner to remove"
    );
    let (mut b, tmp_b) = store.create_temp().unwrap();
    b.write_all(b"second").unwrap();
    assert_eq!(
        store.commit(&tmp_b, &dest, false).unwrap(),
        Commit::Exists,
        "the name has appeared meanwhile"
    );
    assert_eq!(
        std::fs::read(&dest).unwrap(),
        b"first",
        "nothing is replaced"
    );
    assert_eq!(store.commit(&tmp_b, &dest, true).unwrap(), Commit::Ok);
    assert_eq!(std::fs::read(&dest).unwrap(), b"second");
    assert!(!tmp_b.exists(), "a rename moves the temporary file");
    // An entry the listing does not show (a directory) holding the name is `exists` for a link and an error for a rename.
    let dir_dest = tmp.path().join("Dir.vrm");
    std::fs::create_dir(&dir_dest).unwrap();
    assert_eq!(
        store.commit(&tmp_a, &dir_dest, false).unwrap(),
        Commit::Exists
    );
}

// @spec DASH-AV-MDL-020
#[test]
fn the_limits_are_20_models_2_gib_in_all_and_the_largest_upload_the_settings_give() {
    assert_eq!(
        (MODEL_MAX_COUNT, MODEL_MAX_TOTAL_BYTES),
        (20, 2_147_483_648)
    );
    let cfg = serde_json::json!({"dashboard": {"models": {"max_bytes": 5_242_880}}});
    let l = ModelLimits::from_config(&cfg).unwrap();
    assert_eq!(
        (l.max_bytes, l.max_models, l.max_total_bytes),
        (5_242_880, 20, 2_147_483_648)
    );
    assert_eq!(
        ModelLimits::from_config(
            &serde_json::json!({"dashboard": {"models": {"max_bytes": 1.048576e6}}})
        )
        .unwrap()
        .max_bytes,
        1_048_576,
        "a whole number written as a float"
    );
    for bad in [
        serde_json::json!({}),
        serde_json::json!({"dashboard": {"models": {"max_bytes": 0}}}),
        serde_json::json!({"dashboard": {"models": {"max_bytes": "5"}}}),
        serde_json::json!({"dashboard": {"models": {"max_bytes": 1.5}}}),
    ] {
        assert_eq!(
            ModelLimits::from_config(&bad).unwrap_err(),
            "dashboard.models.max_bytes is not a positive integer"
        );
    }
}
