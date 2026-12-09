//! The avatar model read and delete routes and the `/avatar` page (DSRV-RTE-088 to -096). Ported from
//! `services/dashboard/test/models.test.ts`, `models-applied.test.ts`, `models-transport.test.ts` and `relay-routes.test.ts`. Every test
//! builds its model folder, its UI and its settings store in its own temporary directory and deletes nothing outside it.
mod common;
use cohost_dashboard::avatar::AvatarModels;
use cohost_dashboard::config::Framing;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::model_routes::{file_body, gate_refusal, not_modified, open_model};
use cohost_dashboard::models::{
    JudgeEvent, MODEL_MAX_COUNT, ModelLimits, ModelName, ModelStore, models_dir,
};
use cohost_dashboard::routes;
use common::*;
use serde_json::Value;
use std::fs::File;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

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

fn model(title: &str, bin: usize) -> Vec<u8> {
    glb(
        &format!(
            r#"{{"asset":{{"version":"2.0"}},"extensionsUsed":["VRMC_vrm"],"extensions":{{"VRMC_vrm":{{"specVersion":"1.0","meta":{{"name":"{title}"}}}}}}}}"#
        ),
        Some(bin),
    )
}

/// A file that fails the head check, so that it is listed with an `error`.
fn broken() -> Vec<u8> {
    glb(r#"{"asset":{"version":"2.0"}}"#, Some(8))
}

/// The modification time every seeded file gets: 1_700_000_000 s and 123.9 ms, which is 1_700_000_000_123 whole milliseconds.
const MTIME_MS: u64 = 1_700_000_000_123;

fn seed_file(dir: &Path, name: &str, bytes: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::new(1_700_000_000, 123_900_000))
        .unwrap();
}

fn etag_of(len: usize, ms: u64) -> String {
    format!("W/\"{len:x}-{ms:x}\"")
}

struct Rig {
    dir: tempfile::TempDir,
    models: PathBuf,
    ui: PathBuf,
    app: Arc<routes::App>,
    _listeners: Listeners,
    port: u16,
    lan: u16,
}

impl Rig {
    fn ls(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(&self.models)
            .map(|d| {
                d.map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    async fn delete(&self, name: &str) -> Resp {
        raw(
            self.port,
            "DELETE",
            &format!("/avatar/models/{name}"),
            &[("Authorization", &format!("Bearer {TOKEN}"))],
            b"",
        )
        .await
    }
}

/// A server over a fresh temporary directory whose model folder holds `seed` (each file dated `MTIME_MS`) and whose applied model is
/// `applied` (empty for none); the UI holds an `avatar.html`.
async fn rig(seed: &[(&str, Vec<u8>)], applied: &str) -> Rig {
    rig_with(seed, applied, None, ModelLimits::default()).await
}

async fn rig_with(
    seed: &[(&str, Vec<u8>)],
    applied: &str,
    store: Option<Box<dyn FnOnce(PathBuf) -> ModelStore>>,
    limits: ModelLimits,
) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("avatar-data");
    let folder = models_dir(&data);
    for (name, bytes) in seed {
        seed_file(&folder, name, bytes);
    }
    let models = Arc::new(match store {
        Some(make) => AvatarModels {
            store: Arc::new(make(folder.clone())),
            applied: Arc::new(cohost_dashboard::applied::AppliedView::new()),
            limits,
        },
        None => AvatarModels::new(&data, limits),
    });
    models
        .start(&Framing {
            model: applied.to_string(),
            zoom: 1.0,
            offset_y: 0.0,
            turn: 0.0,
        })
        .await
        .unwrap();
    let ui = dir.path().join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(ui.join("index.html"), "<title>index</title>").unwrap();
    std::fs::write(ui.join("avatar.html"), PAGE).unwrap();
    let mut app = build_app(
        open_store(dir.path(), Some(TOKEN)),
        ui.clone(),
        dir.path().join("no-docs"),
    );
    app.models = models;
    let app = Arc::new(app);
    let listeners = start_listeners(ListenerOptions {
        router: routes::router(app.clone()),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap();
    Rig {
        models: folder,
        ui,
        port: listeners.full_addr.port(),
        lan: listeners.lan_addr.port(),
        app,
        _listeners: listeners,
        dir,
    }
}

const PAGE: &str =
    "<!doctype html><title>avatar</title><script src=\"/assets/avatar.js\"></script>";
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' blob: data:; connect-src 'self' blob: data:; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";
const NOT_BUILT_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'self'";

/// The header names a response carried, without those the HTTP library adds on its own (`date`).
fn names(r: &Resp) -> Vec<String> {
    r.names().into_iter().filter(|n| n != "date").collect()
}

fn json(r: &Resp) -> Value {
    serde_json::from_slice(&r.body).unwrap_or_else(|e| panic!("{e}: {}", r.text()))
}

// ------------------------------------------------------------------------------------------------------------------ the page

// @spec DASH-AV-AVP-001, DASH-AV-AVP-002, DSRV-RTE-096
#[tokio::test]
async fn get_and_head_avatar_answer_the_built_page_on_both_listeners_read_per_request_with_the_fixed_policy()
 {
    let r = rig(&[], "").await;
    // The page's bytes need not be UTF-8: they are sent as the file holds them.
    let bytes = b"<p>\xff\xfe raw</p>".to_vec();
    for port in [r.port, r.lan] {
        let g = raw(port, "GET", "/avatar", &[], b"").await;
        assert_eq!(g.status, 200);
        assert_eq!(
            names(&g)[..5],
            [
                "content-type",
                "cache-control",
                "content-length",
                "content-security-policy",
                "x-content-type-options"
            ],
            "the headers, in Node's order"
        );
        assert_eq!(
            g.header("content-type").as_deref(),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(g.header("cache-control").as_deref(), Some("no-cache"));
        assert_eq!(g.header("content-security-policy").as_deref(), Some(CSP));
        assert_eq!(
            g.header("x-content-type-options").as_deref(),
            Some("nosniff")
        );
        assert_eq!(g.text(), PAGE);
        let h = raw(port, "HEAD", "/avatar", &[], b"").await;
        assert_eq!(h.status, 200);
        assert_eq!(h.header("content-security-policy").as_deref(), Some(CSP));
        assert_eq!(
            h.header("content-length").as_deref(),
            Some(PAGE.len().to_string().as_str())
        );
        assert!(h.body.is_empty());
    }
    std::fs::write(r.ui.join("avatar.html"), &bytes).unwrap();
    assert_eq!(get(r.port, "/avatar").await.body, bytes);
    assert!(
        get(r.port, "/").await.text().contains("<title>"),
        "every other route is unaffected"
    );
}

// @spec DASH-AV-AVP-001, DSRV-RTE-096
#[tokio::test]
async fn with_no_avatar_html_or_one_that_is_not_a_regular_file_avatar_is_the_503_not_built_page_with_its_own_policy()
 {
    let r = rig(&[], "").await;
    std::fs::remove_file(r.ui.join("avatar.html")).unwrap();
    for directory in [false, true] {
        if directory {
            std::fs::create_dir(r.ui.join("avatar.html")).unwrap();
        }
        for port in [r.port, r.lan] {
            for method in ["GET", "HEAD"] {
                let x = raw(port, method, "/avatar", &[], b"").await;
                assert_eq!(x.status, 503, "{method} {port}");
                assert_eq!(
                    names(&x)[..5],
                    [
                        "content-type",
                        "cache-control",
                        "content-length",
                        "x-content-type-options",
                        "content-security-policy"
                    ]
                );
                assert_eq!(
                    x.header("content-type").as_deref(),
                    Some("text/html; charset=utf-8")
                );
                assert_eq!(x.header("cache-control").as_deref(), Some("no-store"));
                assert_eq!(
                    x.header("x-content-type-options").as_deref(),
                    Some("nosniff")
                );
                assert_eq!(
                    x.header("content-security-policy").as_deref(),
                    Some(NOT_BUILT_CSP)
                );
                if method == "GET" {
                    let page = x.text();
                    assert_eq!(
                        x.header("content-length").as_deref(),
                        Some(page.len().to_string().as_str())
                    );
                    assert!(page.contains("<title>Avatar renderer not built</title>"));
                    assert!(page.contains("mise run build"));
                    for loads in [
                        "<script", "<link", "<img", "<iframe", "<object", "src=", "href=",
                        "@import", "url(",
                    ] {
                        assert!(!page.contains(loads), "the page loads nothing: {loads}");
                    }
                } else {
                    assert!(x.body.is_empty());
                }
            }
        }
    }
    assert_eq!(
        get(r.port, "/").await.status,
        200,
        "every other route is unaffected"
    );
}

// @spec DSRV-RTE-096
#[tokio::test]
async fn an_avatar_page_that_cannot_be_read_is_the_one_error_rules_500_and_only_get_and_head_are_the_pages()
 {
    let r = rig(&[], "").await;
    let page = r.ui.join("avatar.html");
    std::fs::set_permissions(&page, std::fs::Permissions::from_mode(0o000)).unwrap();
    let x = get(r.port, "/avatar").await;
    std::fs::set_permissions(&page, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(x.status, 500);
    assert!(
        x.text()
            .starts_with("Error: EACCES: permission denied, open '")
            && x.text().ends_with("avatar.html'"),
        "{}",
        x.text()
    );
    for (method, path) in [
        ("POST", "/avatar"),
        ("PUT", "/avatar"),
        ("GET", "/avatar/"),
        ("GET", "/Avatar"),
    ] {
        let y = raw(r.port, method, path, &[], b"").await;
        assert_eq!(
            (y.status, y.text().as_str()),
            (404, "not found"),
            "{method} {path}"
        );
    }
}

// ------------------------------------------------------------------------------------------------------------ the applied model

// @spec DASH-AV-MDL-004, DSRV-RTE-088, DSRV-RTE-089, DSRV-RTE-095
#[tokio::test]
async fn get_and_head_avatar_model_answer_200_with_the_model_headers_in_order_and_the_file_byte_for_byte()
 {
    let bytes = model("body", 4096);
    let r = rig(&[("Aiko.vrm", bytes.clone())], "Aiko.vrm").await;
    let expected = etag_of(bytes.len(), MTIME_MS);
    for method in ["GET", "HEAD"] {
        let x = raw(
            r.port,
            method,
            "/avatar/model",
            &[("Range", "bytes=0-9")],
            b"",
        )
        .await;
        assert_eq!(x.status, 200, "{method}: a Range header is ignored");
        assert_eq!(
            names(&x)[..5],
            [
                "content-type",
                "content-length",
                "x-content-type-options",
                "etag",
                "cache-control"
            ]
        );
        assert_eq!(
            x.header("content-type").as_deref(),
            Some("model/gltf-binary")
        );
        assert_eq!(
            x.header("content-length").as_deref(),
            Some(bytes.len().to_string().as_str())
        );
        assert_eq!(
            x.header("x-content-type-options").as_deref(),
            Some("nosniff")
        );
        assert_eq!(x.header("etag").as_deref(), Some(expected.as_str()));
        assert_eq!(x.header("cache-control").as_deref(), Some("no-cache"));
        assert!(x.header("last-modified").is_none() && x.header("accept-ranges").is_none());
        if method == "GET" {
            assert_eq!(x.body, bytes);
        } else {
            assert!(x.body.is_empty());
        }
    }
}

// @spec DSRV-RTE-089
#[tokio::test]
async fn the_etag_takes_the_modification_time_in_milliseconds_truncated_toward_zero_in_hex_and_a_time_before_1970_has_a_minus_sign()
 {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("A.vrm");
    std::fs::write(&path, b"0123456789").unwrap();
    let set = |t: std::time::SystemTime| {
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(t)
            .unwrap();
        open_model(&path).expect("a regular file opens").etag
    };
    assert_eq!(
        set(UNIX_EPOCH + Duration::new(1_700_000_000, 123_900_000)),
        "W/\"a-18bcfe5687b\""
    );
    assert_eq!(set(UNIX_EPOCH + Duration::new(0, 999_999)), "W/\"a-0\"");
    assert_eq!(set(UNIX_EPOCH - Duration::new(1, 500_000)), "W/\"a--3e8\"");
    assert_eq!(set(UNIX_EPOCH - Duration::new(1, 0)), "W/\"a--3e8\"");
}

// @spec DASH-AV-MDL-005, DSRV-RTE-089
#[tokio::test]
async fn if_none_match_naming_the_etag_a_list_holding_it_or_a_star_answers_304_with_only_etag_and_cache_control()
 {
    let bytes = model("a", 16);
    let r = rig(&[("Aiko.vrm", bytes.clone())], "Aiko.vrm").await;
    let etag = etag_of(bytes.len(), MTIME_MS);
    let bare = etag.trim_start_matches("W/").to_string();
    let wrong = format!("W/\"nope\", {etag}");
    for inm in [etag.as_str(), &wrong, "*", &bare, "W/\"nope\", *"] {
        for (port, path) in [
            (r.port, "/avatar/model"),
            (r.lan, "/avatar/model"),
            (r.port, "/avatar/models/Aiko.vrm"),
        ] {
            for method in ["GET", "HEAD"] {
                let x = raw(port, method, path, &[("If-None-Match", inm)], b"").await;
                assert_eq!(x.status, 304, "{method} {path} {inm}");
                assert!(x.body.is_empty());
                let kept: Vec<String> = names(&x)
                    .into_iter()
                    .filter(|n| {
                        !["connection", "keep-alive", "content-length"].contains(&n.as_str())
                    })
                    .collect();
                assert_eq!(kept, ["etag", "cache-control"], "{inm}");
                assert_eq!(x.header("etag").as_deref(), Some(etag.as_str()));
                assert_eq!(x.header("cache-control").as_deref(), Some("no-cache"));
            }
        }
    }
    for inm in ["W/\"0-0\"", "", "**"] {
        assert_eq!(get_with(&r, inm).await, 200, "{inm:?} matches nothing");
    }
    // Two header lines are one list.
    let two = raw(
        r.port,
        "GET",
        "/avatar/model",
        &[("If-None-Match", "W/\"x\""), ("If-None-Match", &etag)],
        b"",
    )
    .await;
    assert_eq!(two.status, 304);
}

async fn get_with(r: &Rig, inm: &str) -> u16 {
    raw(
        r.port,
        "GET",
        "/avatar/model",
        &[("If-None-Match", inm)],
        b"",
    )
    .await
    .status
}

// @spec DSRV-RTE-090
#[test]
fn if_none_match_is_split_at_commas_trimmed_of_javascript_whitespace_and_weak_prefixes_and_a_star_matches_among_others()
 {
    let e = "W/\"1a-18b\"";
    // Every row was probed against the Node route's own function.
    for (inm, want) in [
        ("", false),
        ("*", true),
        (" * ", true),
        ("a, *", true),
        ("*,", true),
        ("**", false),
        ("\u{a0}*", true),
        ("W/\"1a-18b\"", true),
        ("\"1a-18b\"", true),
        ("  W/\"1a-18b\"  ", true),
        ("W/\"1a-18b\",W/\"x\"", true),
        ("\"x\", \"1a-18b\"", true),
        ("\u{feff}\"1a-18b\"", true),
        ("w/\"1a-18b\"", false),
        ("W/W/\"1a-18b\"", false),
        ("W/ \"1a-18b\"", false),
        (",", false),
        ("\"1a-18b\"\"", false),
        ("W/\"1A-18B\"", false),
    ] {
        assert_eq!(not_modified(inm, e), want, "{inm:?}");
    }
}

// @spec DASH-AV-MDL-006, DSRV-RTE-094
#[tokio::test]
async fn no_model_applied_or_an_applied_name_with_no_file_is_404_json_whose_detail_holds_no_file_name()
 {
    let none = rig(&[], "").await;
    let a = get(none.port, "/avatar/model").await;
    assert_eq!(a.status, 404);
    assert_eq!(a.text(), r#"{"ok":false,"detail":"no model is applied"}"#);
    assert_eq!(names(&a)[..2], ["content-type", "cache-control"]);
    assert_eq!(
        a.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(a.header("cache-control").as_deref(), Some("no-store"));
    // The name is applied from a file that is later gone.
    let gone = rig(&[("Ghostly.vrm", model("g", 8))], "Ghostly.vrm").await;
    std::fs::remove_file(gone.models.join("Ghostly.vrm")).unwrap();
    for method in ["GET", "HEAD"] {
        let b = raw(gone.port, method, "/avatar/model", &[], b"").await;
        assert_eq!(b.status, 404);
        if method == "GET" {
            assert_eq!(
                b.text(),
                r#"{"ok":false,"detail":"the applied model has no file in the model store"}"#
            );
        }
    }
}

// @spec DASH-AV-MDL-006, DASH-AV-MDL-007
#[tokio::test]
async fn an_applied_model_whose_file_is_a_symbolic_link_is_not_served_and_the_same_name_as_a_regular_file_is()
 {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.vrm"), model("secret", 8)).unwrap();
    let r = rig(&[("Real.vrm", model("real", 8))], "Real.vrm").await;
    assert_eq!(get(r.port, "/avatar/model").await.status, 200);
    std::fs::remove_file(r.models.join("Real.vrm")).unwrap();
    symlink(outside.path().join("secret.vrm"), r.models.join("Real.vrm")).unwrap();
    let x = get(r.port, "/avatar/model").await;
    assert_eq!(x.status, 404);
    assert!(!x.text().contains("secret") && !x.text().contains("Real"));
}

// @spec DSRV-RTE-088
#[test]
fn a_model_file_is_opened_without_following_a_link_and_only_when_it_is_a_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::write(p.join("Real.vrm"), model("r", 8)).unwrap();
    std::fs::create_dir(p.join("Dir.vrm")).unwrap();
    symlink(p.join("Real.vrm"), p.join("Link.vrm")).unwrap();
    let fifo = std::ffi::CString::new(p.join("Fifo.vrm").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    let real = open_model(&p.join("Real.vrm")).expect("a regular file");
    assert_eq!(
        real.len,
        std::fs::metadata(p.join("Real.vrm")).unwrap().len()
    );
    for not in ["Dir.vrm", "Link.vrm", "Fifo.vrm", "Missing.vrm"] {
        assert!(open_model(&p.join(not)).is_none(), "{not}");
    }
}

/// The body of the file `bytes` opened by `open_model`, with `change` made to the file after the open, as the bytes the stream sent or
/// the error it ended in.
async fn streamed_after(bytes: &[u8], change: impl FnOnce(&Path)) -> Result<Vec<u8>, axum::Error> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("M.vrm");
    std::fs::write(&path, bytes).unwrap();
    let opened = open_model(&path).unwrap();
    change(&path);
    let body = file_body(opened.file, opened.len);
    axum::body::to_bytes(body, usize::MAX)
        .await
        .map(|b| b.to_vec())
}

// @spec DSRV-RTE-097
#[tokio::test]
async fn a_file_that_shrinks_after_it_was_opened_ends_the_body_in_an_error_after_the_bytes_it_still_holds()
 {
    let all = model("s", 200 * 1024);
    let kept = 100 * 1024;
    let got = streamed_after(&all, |p| {
        File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_len(kept as u64)
            .unwrap();
    })
    .await;
    assert!(got.is_err(), "a short file is an error, not a short body");
    let got = streamed_after(&all, |p| {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_len(0)
            .unwrap();
    })
    .await;
    assert!(got.is_err(), "an emptied file is an error too");
}

// @spec DSRV-RTE-098
#[tokio::test]
async fn a_file_that_grows_after_it_was_opened_is_sent_to_the_declared_length_and_no_more() {
    let all = model("g", 100 * 1024);
    let got = streamed_after(&all, |p| {
        use std::io::Write;
        let mut f = File::options().append(true).open(p).unwrap();
        f.write_all(&[7u8; 70 * 1024]).unwrap();
    })
    .await
    .expect("a longer file is not an error");
    assert!(
        got == all,
        "exactly the declared length, the first bytes of the file"
    );
}

// @spec DSRV-RTE-088, DSRV-RTE-097
#[tokio::test]
async fn a_large_model_is_streamed_a_client_that_leaves_closes_the_file_and_a_file_that_ends_early_cuts_the_connection()
 {
    let big = model("big", 24 * 1024 * 1024);
    let r = rig(
        &[("Big.vrm", big.clone()), ("Aiko.vrm", model("a", 8))],
        "Aiko.vrm",
    )
    .await;
    let folder = std::fs::canonicalize(&r.models).unwrap();
    let open_here = || -> Vec<PathBuf> {
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
            .filter(|l| l.starts_with(&folder))
            .collect()
    };
    // Served whole, a 304 and a HEAD leave nothing open.
    let whole = get(r.port, "/avatar/models/Big.vrm").await;
    assert_eq!(whole.body.len(), big.len());
    assert!(whole.body == big, "the bytes are the file's");
    let etag = whole.header("etag").unwrap();
    raw(
        r.port,
        "GET",
        "/avatar/models/Big.vrm",
        &[("If-None-Match", &etag)],
        b"",
    )
    .await;
    raw(r.port, "HEAD", "/avatar/models/Big.vrm", &[], b"").await;
    eventually(
        "a file stays open after a served, 304 and HEAD answer",
        || open_here().is_empty(),
    )
    .await;
    // A client that leaves after its first bytes.
    let mut s = TcpStream::connect(("127.0.0.1", r.port)).await.unwrap();
    let request = format!(
        "GET /avatar/models/Big.vrm HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
        r.port
    );
    s.write_all(request.as_bytes()).await.unwrap();
    let mut some = vec![0u8; 4096];
    s.read_exact(&mut some).await.unwrap();
    assert!(
        !open_here().is_empty(),
        "the stream holds the file while the client reads"
    );
    drop(s);
    eventually("a file stays open after a client left", || {
        open_here().is_empty()
    })
    .await;
    // A file that shrinks after the headers: the body ends before its length, so the connection is cut.
    let mut s = TcpStream::connect(("127.0.0.1", r.port)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut head = vec![0u8; 4096];
    s.read_exact(&mut head).await.unwrap();
    File::options()
        .write(true)
        .open(r.models.join("Big.vrm"))
        .unwrap()
        .set_len(0)
        .unwrap();
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut rest)).await;
    assert!(
        head.len() + rest.len() < big.len(),
        "the connection ended before the whole body"
    );
}

// @spec DASH-AV-MDL-007
#[tokio::test]
async fn a_request_path_never_reaches_a_file_traversal_separators_nul_and_odd_encodings_are_404() {
    let r = rig(&[("Aiko.vrm", model("a", 8))], "").await;
    std::fs::write(
        r.dir.path().join("avatar-data/dashboard/outside.vrm"),
        model("o", 8),
    )
    .unwrap();
    for n in [
        "..%2Foutside.vrm",
        "%2e%2e%2foutside.vrm",
        "..%5Coutside.vrm",
        "Aiko.vrm%00",
        "Aiko.vrm%00.vrm",
        "%2FAiko.vrm",
        "Aiko.vrm/",
        "%E0%A4%A",
        "..",
        ".",
        "",
        "a/b.vrm",
    ] {
        let x = get(r.port, &format!("/avatar/models/{n}")).await;
        assert_eq!(x.status, 404, "{n}");
    }
    assert_eq!(
        json(&get(r.port, "/avatar/models").await)["models"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

// @spec DASH-AV-MDL-008, DASH-AV-AVR-026
#[tokio::test]
async fn avatar_model_is_served_on_both_listeners_without_a_token_and_reads_the_applied_view() {
    let r = rig(
        &[("Aiko.vrm", model("a", 8)), ("Bea.vrm", model("b", 8))],
        "Aiko.vrm",
    )
    .await;
    let full = get(r.port, "/avatar/model").await;
    assert_eq!(full.status, 200);
    let lan = raw(r.lan, "GET", "/avatar/model", &[], b"").await;
    assert_eq!((lan.status, &lan.body), (200, &full.body));
    assert_eq!(
        raw(r.lan, "HEAD", "/avatar/model", &[], b"").await.status,
        200
    );
    // A saved selection is served at once: the route reads the applied view, nothing stored.
    r.app.models.applied.apply(
        &Framing {
            model: "Bea.vrm".into(),
            zoom: 1.0,
            offset_y: 0.0,
            turn: 0.0,
        },
        &r.app.models.store.loadable().unwrap(),
    );
    assert_ne!(get(r.port, "/avatar/model").await.body, full.body);
    assert_eq!(
        json(&get(r.port, "/avatar/models").await)["active"],
        "Bea.vrm"
    );
}

// ----------------------------------------------------------------------------------------------------------------- the named model

// @spec DASH-AV-MDL-009
#[tokio::test]
async fn get_and_head_of_a_listed_model_serve_it_as_avatar_model_does_an_error_model_or_bad_name_is_404_and_the_lan_listener_404()
 {
    let good = model("good", 256);
    let r = rig(&[("Aiko.vrm", good.clone()), ("Broken.vrm", broken())], "").await;
    let res = get(r.port, "/avatar/models/Aiko.vrm").await;
    assert_eq!(res.status, 200);
    assert_eq!(
        names(&res)[..5],
        [
            "content-type",
            "content-length",
            "x-content-type-options",
            "etag",
            "cache-control"
        ]
    );
    assert_eq!(
        res.header("etag").as_deref(),
        Some(etag_of(good.len(), MTIME_MS).as_str())
    );
    assert_eq!(res.body, good);
    assert_eq!(
        raw(r.port, "HEAD", "/avatar/models/Aiko.vrm", &[], b"")
            .await
            .header("etag"),
        res.header("etag")
    );
    assert_eq!(
        get(r.port, "/avatar/models/aiko.vrm").await.body,
        good,
        "a name is matched without regard to ASCII case"
    );
    for (n, why) in [
        ("Broken.vrm", "listed with an error"),
        ("Unknown.vrm", "unknown"),
        ("not%20a%20name", "outside the grammar"),
        ("Aiko.VRM", "upper-case extension"),
    ] {
        let x = get(r.port, &format!("/avatar/models/{n}")).await;
        assert_eq!(x.status, 404, "{why}");
        assert_eq!(
            x.text(),
            r#"{"ok":false,"detail":"no listed model has that name"}"#
        );
    }
    for method in ["GET", "HEAD"] {
        let x = raw(r.lan, method, "/avatar/models/Aiko.vrm", &[], b"").await;
        assert_eq!(
            (x.status, x.text()),
            (
                404,
                if method == "GET" {
                    "not found".to_string()
                } else {
                    String::new()
                }
            )
        );
    }
}

// ----------------------------------------------------------------------------------------------------------------- the listing

// @spec DASH-AV-MDL-010, DASH-AV-MDL-011, DSRV-RTE-094
#[tokio::test]
async fn the_listing_answers_the_sorted_models_the_limits_and_the_active_name_with_the_members_in_node_order_ungated()
 {
    let limits = ModelLimits {
        max_bytes: 5 * 1024 * 1024,
        ..ModelLimits::default()
    };
    let r = rig_with(
        &[
            ("b.vrm", model("b", 8)),
            ("A.vrm", model("a", 8)),
            ("c.vrm", model("c", 8)),
            ("Bad.vrm", broken()),
        ],
        "b.vrm",
        None,
        limits,
    )
    .await;
    let res = get(r.port, "/avatar/models").await;
    assert_eq!(res.status, 200);
    assert_eq!(names(&res)[..2], ["content-type", "cache-control"]);
    assert_eq!(
        res.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(res.header("cache-control").as_deref(), Some("no-store"));
    let j = json(&res);
    assert_eq!(
        j.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["models", "active", "maxBytes", "maxModels", "maxTotalBytes"]
    );
    let listed: Vec<&str> = j["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["A.vrm", "b.vrm", "Bad.vrm", "c.vrm"]);
    assert_eq!(j["active"], "b.vrm");
    assert_eq!(j["maxBytes"], 5 * 1024 * 1024);
    assert_eq!(j["maxModels"], MODEL_MAX_COUNT);
    assert_eq!(j["maxTotalBytes"], 2_147_483_648u64);
    let keys = |i: usize| {
        j["models"][i]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        keys(0),
        [
            "name",
            "bytes",
            "modified",
            "active",
            "vrm",
            "title",
            "authors",
            "license",
            "usage",
            "expressions"
        ]
    );
    assert_eq!(
        keys(2),
        [
            "name",
            "bytes",
            "modified",
            "active",
            "error",
            "vrm",
            "title",
            "authors",
            "license",
            "usage",
            "expressions"
        ]
    );
    assert_eq!(j["models"][0]["modified"], MTIME_MS);
    assert_eq!(j["models"][1]["active"], true);
    assert_eq!(j["models"][2]["vrm"], Value::Null);
    assert_eq!(j["models"][2]["license"], Value::Null);
    assert_eq!(j["models"][2]["authors"], serde_json::json!([]));
    assert!(j["models"][2]["error"].is_string());
    assert_eq!(
        raw(r.lan, "GET", "/avatar/models", &[], b"").await.text(),
        "not found"
    );
    let empty = rig(&[], "").await;
    assert_eq!(
        get(empty.port, "/avatar/models").await.text(),
        r#"{"models":[],"active":null,"maxBytes":104857600,"maxModels":20,"maxTotalBytes":2147483648}"#
    );
}

// @spec DSRV-RTE-095
#[tokio::test]
async fn every_other_method_of_the_model_paths_falls_to_the_router_404_and_an_empty_name_is_the_names_404()
 {
    let r = rig(&[("Aiko.vrm", model("a", 8))], "").await;
    let auth = format!("Bearer {TOKEN}");
    let h = [("Authorization", auth.as_str())];
    for (method, path) in [
        ("POST", "/avatar/model"),
        ("PUT", "/avatar/model"),
        ("DELETE", "/avatar/model"),
        ("HEAD", "/avatar/models"),
        ("DELETE", "/avatar/models"),
        ("PUT", "/avatar/models"),
        ("POST", "/avatar/models/Aiko.vrm"),
        ("PUT", "/avatar/models/Aiko.vrm"),
        ("PATCH", "/avatar/models/Aiko.vrm"),
        ("GET", "/avatar/models/Aiko.vrm/x"),
        ("GET", "/avatar/model/"),
        ("GET", "/avatar/modelsx"),
    ] {
        let x = raw(r.port, method, path, &h, b"").await;
        let (status, text) = if path.ends_with("/x") {
            (
                404,
                r#"{"ok":false,"detail":"no listed model has that name"}"#,
            )
        } else {
            (404, if method == "HEAD" { "" } else { "not found" })
        };
        assert_eq!(
            (x.status, x.text().as_str()),
            (status, text),
            "{method} {path}"
        );
    }
    assert_eq!(r.ls(), ["Aiko.vrm"]);
    assert_eq!(
        get(r.port, "/avatar/models/").await.text(),
        r#"{"ok":false,"detail":"no listed model has that name"}"#
    );
}

// ----------------------------------------------------------------------------------------------------------------------- delete

// @spec DASH-AV-MDL-033, DSRV-RTE-091
#[tokio::test]
async fn delete_is_404_on_the_lan_listener_and_checks_host_origin_token_name_and_applied_model_in_that_order_with_no_size_check()
 {
    let r = rig(
        &[("Aiko.vrm", model("a", 8)), ("Active.vrm", model("act", 8))],
        "Active.vrm",
    )
    .await;
    let auth = format!("Bearer {TOKEN}");
    let a = ("Authorization", auth.as_str());
    assert_eq!(
        del(r.lan, "/avatar/models/Aiko.vrm", &[a]).await.status,
        404
    );
    assert_eq!(
        del(
            r.port,
            "/avatar/models/Aiko.vrm",
            &[
                a,
                ("Host", "evil.example"),
                ("Origin", "http://evil.example")
            ]
        )
        .await
        .status,
        403,
        "Host"
    );
    assert_eq!(
        del(
            r.port,
            "/avatar/models/Aiko.vrm",
            &[a, ("Origin", "http://evil.example")]
        )
        .await
        .status,
        403,
        "Origin before the token"
    );
    assert_eq!(
        del(
            r.port,
            "/avatar/models/Nope.vrm",
            &[("Origin", "http://evil.example")]
        )
        .await
        .status,
        403
    );
    assert_eq!(
        del(r.port, "/avatar/models/Nope.vrm", &[]).await.status,
        401,
        "token before the name"
    );
    assert_eq!(
        del(
            r.port,
            "/avatar/models/Active.vrm",
            &[(
                "Authorization",
                "Bearer wrong-wrong-wrong-wrong-wrong-wrong-0"
            )]
        )
        .await
        .status,
        401,
        "token before the applied check"
    );
    assert_eq!(
        r.delete("Nope.vrm").await.status,
        404,
        "name before the applied check"
    );
    assert_eq!(r.delete("Active.vrm").await.status, 409);
    assert_eq!(r.ls(), ["Active.vrm", "Aiko.vrm"]);
    let big = vec![0u8; 2 * 1024 * 1024];
    let x = raw(r.port, "DELETE", "/avatar/models/Aiko.vrm", &[a], &big).await;
    assert_eq!(x.status, 200, "no size check applies");
    assert_eq!(r.ls(), ["Active.vrm"]);
}

// @spec DSRV-RTE-091
#[tokio::test]
async fn the_gates_refusal_of_a_delete_is_the_json_of_the_model_routes_with_the_connection_closed_in_node_header_order()
 {
    let r = rig(&[("Aiko.vrm", model("a", 8))], "").await;
    for headers in [
        vec![],
        vec![(
            "Authorization",
            "Bearer wrong-wrong-wrong-wrong-wrong-wrong-0",
        )],
        vec![("Authorization", "Basic x")],
    ] {
        let x = raw(r.port, "DELETE", "/avatar/models/Aiko.vrm", &headers, b"").await;
        assert_eq!(x.status, 401);
        assert_eq!(
            names(&x),
            [
                "content-type",
                "cache-control",
                "www-authenticate",
                "connection",
                "content-length"
            ]
        );
        assert_eq!(x.header("www-authenticate").as_deref(), Some("Bearer"));
        assert_eq!(x.header("connection").as_deref(), Some("close"));
        assert_eq!(
            x.text(),
            r#"{"ok":false,"detail":"the control token is missing or wrong"}"#
        );
    }
    // The 429 of too many checks waiting: the same form with `retry-after`.
    let busy = gate_refusal(true);
    assert_eq!(busy.status(), 429);
    let h: Vec<(String, String)> = busy
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_string()))
        .collect();
    assert_eq!(
        h,
        [
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
            ("retry-after", "1"),
            ("connection", "close")
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
    );
    let body = axum::body::to_bytes(busy.into_body(), 4096).await.unwrap();
    assert_eq!(
        body,
        r#"{"ok":false,"detail":"too many token checks are waiting; try again in a second"}"#
    );
    let bad = gate_refusal(false);
    assert_eq!(bad.status(), 401);
    assert_eq!(r.ls(), ["Aiko.vrm"]);
}

// @spec DASH-AV-MDL-034
#[tokio::test]
async fn a_name_outside_the_grammar_undecodable_or_matching_no_stored_model_is_404_and_deletes_nothing()
 {
    let r = rig(&[("Aiko.vrm", model("a", 8))], "").await;
    std::fs::write(r.models.join("notes.txt"), b"n").unwrap();
    std::fs::create_dir(r.models.join("Dir.vrm")).unwrap();
    for n in [
        "..%2FAiko.vrm",
        "%2e%2e%2f",
        "notes.txt",
        "Aiko.VRM",
        "Aiko.vrm%00",
        "%E0%A4%A",
        "Unknown.vrm",
        "a%2Fb.vrm",
        &format!("{}.vrm", "x".repeat(90)),
        "Dir.vrm",
        "",
    ] {
        let x = r.delete(n).await;
        assert_eq!(x.status, 404, "{n}");
        assert_eq!(
            x.text(),
            r#"{"ok":false,"detail":"no stored model has that name"}"#,
            "{n}"
        );
        assert_eq!(names(&x)[..2], ["content-type", "cache-control"]);
    }
    assert_eq!(r.ls(), ["Aiko.vrm", "Dir.vrm", "notes.txt"]);
    assert_eq!(
        r.delete("AIKO.vrm").await.status,
        200,
        "a valid name for a stored model is deleted"
    );
}

// @spec DASH-AV-MDL-035
#[tokio::test]
async fn the_applied_model_by_any_ascii_case_is_409_and_stays() {
    let r = rig(&[("Aiko.vrm", model("a", 8))], "aiko.vrm").await;
    for n in ["Aiko.vrm", "AIKO.vrm", "aiko.vrm"] {
        let x = r.delete(n).await;
        assert_eq!(x.status, 409, "{n}");
        assert_eq!(
            x.text(),
            r#"{"ok":false,"detail":"that model is applied: select another model, or none, and save first"}"#
        );
    }
    assert_eq!(r.ls(), ["Aiko.vrm"]);
}

// @spec DASH-AV-MDL-036, DSRV-RTE-093
#[tokio::test]
async fn deleting_a_stored_model_that_is_not_applied_removes_it_by_any_ascii_case_and_answers_200_ok_true()
 {
    let r = rig(
        &[("Aiko.vrm", model("a", 8)), ("Bea.vrm", model("b", 8))],
        "Bea.vrm",
    )
    .await;
    let x = r.delete("AIKO.vrm").await;
    assert_eq!(x.status, 200);
    assert_eq!(x.text(), r#"{"ok":true}"#);
    assert_eq!(names(&x)[..2], ["content-type", "cache-control"]);
    assert_eq!(x.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(r.ls(), ["Bea.vrm"]);
    assert_eq!(get(r.port, "/avatar/models/Aiko.vrm").await.status, 404);
}

// @spec DSRV-RTE-093, DSRV-RTE-087
#[test]
fn the_store_unlinks_the_entry_of_its_own_folder_without_following_a_link_and_never_removes_a_directory()
 {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.vrm"), b"secret").unwrap();
    let store = ModelStore::new(dir.path().join("models"));
    let folder = dir.path().join("models");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Real.vrm"), b"x").unwrap();
    std::fs::create_dir(folder.join("Dir.vrm")).unwrap();
    symlink(outside.path().join("secret.vrm"), folder.join("Link.vrm")).unwrap();
    let name = |n: &str| ModelName::new(n).unwrap();
    store.remove(&name("Real.vrm")).unwrap();
    assert!(!folder.join("Real.vrm").exists());
    store.remove(&name("Link.vrm")).unwrap();
    assert!(
        std::fs::symlink_metadata(folder.join("Link.vrm")).is_err(),
        "a link is unlinked"
    );
    assert_eq!(
        std::fs::read(outside.path().join("secret.vrm")).unwrap(),
        b"secret",
        "the link's target is untouched"
    );
    let e = store.remove(&name("Dir.vrm")).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::EISDIR));
    assert!(
        folder.join("Dir.vrm").is_dir(),
        "a directory is never removed"
    );
    let e = store.remove(&name("Missing.vrm")).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::ENOENT));
}

/// Deletes `Gone.vrm` with the entry swapped, once the delete has listed it as a regular file, by `swap`; the answer is the delete's.
async fn delete_swapped_after_the_listing(
    r: &Rig,
    p: Parked,
    swap: impl FnOnce(&Path) + Send,
) -> Resp {
    p.armed.store(true, Ordering::SeqCst);
    let (entered, release) = (p.entered, p.release);
    let folder = r.models.clone();
    let swapper = async move {
        let (name, release) = tokio::task::spawn_blocking(move || {
            (
                entered
                    .recv_timeout(Duration::from_secs(10))
                    .expect("the delete reached its listing"),
                release,
            )
        })
        .await
        .unwrap();
        assert_eq!(name, "Gone.vrm");
        swap(&folder);
        release.send(()).unwrap();
    };
    let (answer, ()) = tokio::join!(r.delete("Gone.vrm"), swapper);
    answer
}

// @spec DSRV-RTE-093
#[tokio::test]
async fn an_entry_swapped_for_a_link_after_the_listing_is_unlinked_and_the_target_outside_stays() {
    let (make, p) = parked();
    let r = rig_with(&[], "", Some(make), ModelLimits::default()).await;
    seed_file(&r.models, "Gone.vrm", &model("g", 8));
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("secret.vrm");
    std::fs::write(&target, b"secret").unwrap();
    let t = target.clone();
    let x = delete_swapped_after_the_listing(&r, p, move |folder| {
        std::fs::remove_file(folder.join("Gone.vrm")).unwrap();
        symlink(&t, folder.join("Gone.vrm")).unwrap();
    })
    .await;
    assert_eq!(x.status, 200, "{}", x.text());
    assert!(r.ls().is_empty(), "the link is gone");
    assert_eq!(std::fs::read(&target).unwrap(), b"secret");
}

// @spec DSRV-RTE-093
#[tokio::test]
async fn an_entry_swapped_for_a_directory_after_the_listing_is_nodes_eisdir_500_and_the_directory_stays()
 {
    let (make, p) = parked();
    let r = rig_with(&[], "", Some(make), ModelLimits::default()).await;
    seed_file(&r.models, "Gone.vrm", &model("g", 8));
    let x = delete_swapped_after_the_listing(&r, p, |folder| {
        std::fs::remove_file(folder.join("Gone.vrm")).unwrap();
        std::fs::create_dir(folder.join("Gone.vrm")).unwrap();
    })
    .await;
    assert_eq!(x.status, 500);
    assert_eq!(
        x.text(),
        format!(
            "Error: EISDIR: illegal operation on a directory, unlink '{}'",
            r.models.join("Gone.vrm").display()
        )
    );
    assert!(r.models.join("Gone.vrm").is_dir());
}

// @spec DSRV-RTE-093
#[tokio::test]
async fn a_failed_unlink_is_a_500_with_nodes_string_of_the_error_and_the_file_stays() {
    // Root can write to a folder whatever its mode, so the unlink would succeed.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: the effective uid is 0, which a 0555 folder does not stop");
        return;
    }
    let r = rig(&[("Aiko.vrm", model("a", 8))], "").await;
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o555)).unwrap();
    let x = r.delete("Aiko.vrm").await;
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(x.status, 500);
    assert_eq!(
        x.text(),
        format!(
            "Error: EACCES: permission denied, unlink '{}'",
            r.models.join("Aiko.vrm").display()
        )
    );
    assert_eq!(r.ls(), ["Aiko.vrm"]);
}

// ----------------------------------------------------------------------------------------------------- the lock and the task

/// A store whose listing parks in the judgement of a file it has not seen, once `armed`, until the test lets it go. The delete lists
/// inside the lock, so the park tells the test that the delete holds it.
struct Parked {
    armed: Arc<AtomicBool>,
    entered: Receiver<String>,
    release: Sender<()>,
}

fn parked() -> (Box<dyn FnOnce(PathBuf) -> ModelStore>, Parked) {
    let armed = Arc::new(AtomicBool::new(false));
    let (entered_tx, entered) = channel();
    let (release, release_rx) = channel::<()>();
    let (entered_tx, release_rx) = (Mutex::new(entered_tx), Mutex::new(release_rx));
    let flag = armed.clone();
    let make = Box::new(move |folder: PathBuf| {
        ModelStore::new(folder).with_probe(Arc::new(move |e| {
            if let JudgeEvent::Judging(name) = e
                && flag.load(Ordering::SeqCst)
            {
                entered_tx.lock().unwrap().send(name).unwrap();
                let _ = release_rx.lock().unwrap().recv();
            }
        }))
    });
    (
        make,
        Parked {
            armed,
            entered,
            release,
        },
    )
}

// @spec DSRV-RTE-092
#[tokio::test]
async fn a_delete_lists_and_checks_the_applied_model_inside_the_lock_so_a_selection_made_meanwhile_is_seen()
 {
    let (make, p) = parked();
    let r = rig_with(
        &[("Bea.vrm", model("b", 8))],
        "",
        Some(make),
        ModelLimits::default(),
    )
    .await;
    // A file added after the start has no cached head: the delete's listing judges it, and parks.
    seed_file(&r.models, "Later.vrm", &model("later", 8));
    p.armed.store(true, Ordering::SeqCst);
    let port = r.port;
    let delete = tokio::spawn(async move {
        raw(
            port,
            "DELETE",
            "/avatar/models/Bea.vrm",
            &[("Authorization", &format!("Bearer {TOKEN}"))],
            b"",
        )
        .await
    });
    let (entered, release) = (p.entered, p.release);
    let (name, release) = tokio::task::spawn_blocking(move || {
        (
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("the delete reached its listing"),
            release,
        )
    })
    .await
    .unwrap();
    assert_eq!(name, "Later.vrm");
    let applied = &r.app.models.applied;
    assert!(
        futures_util::FutureExt::now_or_never(applied.lock()).is_none(),
        "the delete holds the applied view's lock while it lists"
    );
    // A selection made while the delete is inside its lock is the one its applied check sees.
    applied.apply(
        &Framing {
            model: "Bea.vrm".into(),
            zoom: 1.0,
            offset_y: 0.0,
            turn: 0.0,
        },
        &[cohost_dashboard::config::Loadable {
            name: "Bea.vrm".into(),
            version: "x".into(),
        }],
    );
    release.send(()).unwrap();
    let x = delete.await.unwrap();
    assert_eq!(x.status, 409, "{}", x.text());
    assert!(r.models.join("Bea.vrm").exists());
}

// @spec DSRV-RTE-092
#[tokio::test]
async fn a_delete_whose_client_has_left_runs_to_its_end_and_removes_the_file() {
    let (make, p) = parked();
    let r = rig_with(&[], "", Some(make), ModelLimits::default()).await;
    seed_file(&r.models, "Gone.vrm", &model("g", 8));
    p.armed.store(true, Ordering::SeqCst);
    let mut s = TcpStream::connect(("127.0.0.1", r.port)).await.unwrap();
    let request = format!(
        "DELETE /avatar/models/Gone.vrm HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n",
        r.port
    );
    s.write_all(request.as_bytes()).await.unwrap();
    let (entered, release) = (p.entered, p.release);
    let (name, release) = tokio::task::spawn_blocking(move || {
        (
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("the delete reached its listing"),
            release,
        )
    })
    .await
    .unwrap();
    assert_eq!(
        name, "Gone.vrm",
        "the delete is inside its lock and listing"
    );
    drop(s); // the client leaves while the work is in flight
    release.send(()).unwrap();
    let folder = r.models.clone();
    eventually(
        "the file of a delete whose client left is still there",
        || !folder.join("Gone.vrm").exists(),
    )
    .await;
}

// @spec DSRV-RTE-092
#[tokio::test]
async fn a_delete_whose_client_leaves_during_the_gate_check_is_still_made() {
    let r = rig(&[("Gone.vrm", model("g", 8))], "").await;
    // The gate reads the verifier on the blocking pool under the settings store's lock: holding that lock holds the check.
    let (locked_tx, locked) = channel::<()>();
    let (release, release_rx) = channel::<()>();
    let store = r.app.store.clone();
    let holder = std::thread::spawn(move || {
        let _held = store.lock().unwrap();
        locked_tx.send(()).unwrap();
        let _ = release_rx.recv();
    });
    locked.recv_timeout(Duration::from_secs(10)).unwrap();
    let before = Arc::strong_count(&r.app.store);
    let mut s = TcpStream::connect(("127.0.0.1", r.port)).await.unwrap();
    let request = format!(
        "DELETE /avatar/models/Gone.vrm HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n",
        r.port
    );
    s.write_all(request.as_bytes()).await.unwrap();
    // The check's job on the blocking pool owns a clone of the store until it has the lock and is done.
    eventually("the gate's check never began", || {
        Arc::strong_count(&r.app.store) > before
    })
    .await;
    drop(s); // the client leaves during the gate check
    // The server's reactor has seen the close once it has answered a request made after it, on another connection.
    assert_eq!(get(r.port, "/avatar/models").await.status, 200);
    release.send(()).unwrap();
    holder.join().unwrap();
    let folder = r.models.clone();
    eventually(
        "the file of a delete whose client left during the gate check is still there",
        || !folder.join("Gone.vrm").exists(),
    )
    .await;
}

async fn del(port: u16, path: &str, h: &[(&str, &str)]) -> Resp {
    raw(port, "DELETE", path, h, b"").await
}

async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < Duration::from_secs(15), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
