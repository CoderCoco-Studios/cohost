//! `POST /avatar/models`, the model upload (DSRV-RTE-099 to -105). Ported from `services/dashboard/test/models-upload.test.ts` and
//! `models-transport.test.ts`. Every test builds its model folder, its UI and its settings store in its own temporary directory, and no
//! test sends more than a few hundred KiB: the size limits, the idle limit and the model count are injected small.
mod common;
use cohost_dashboard::avatar::AvatarModels;
use cohost_dashboard::config::Framing;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::models::{ModelLimits, ModelStore, models_dir};
use cohost_dashboard::routes;
use common::*;
use serde_json::Value;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

// ------------------------------------------------------------------------------------------------------------------ fixtures

/// A glTF binary built as `models-rig.ts` builds it: the header, a JSON chunk padded with spaces to a multiple of 4 and a BIN chunk.
struct Glb {
    json: String,
    magic: &'static [u8; 4],
    version: u32,
    chunk_type: u32,
    bin: usize,
    /// The JSON chunk length the head declares, when it is not the chunk's own.
    declared_json: Option<u32>,
    /// The total length the head declares, when it is not the body's own.
    declared_total: Option<u32>,
}

impl Glb {
    fn new(json: &str) -> Glb {
        Glb {
            json: json.to_string(),
            magic: b"glTF",
            version: 2,
            chunk_type: 0x4e4f_534a,
            bin: 8,
            declared_json: None,
            declared_total: None,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut body = self.json.as_bytes().to_vec();
        while !body.len().is_multiple_of(4) {
            body.push(b' ');
        }
        let mut rest = Vec::new();
        rest.extend(
            self.declared_json
                .unwrap_or(body.len() as u32)
                .to_le_bytes(),
        );
        rest.extend(self.chunk_type.to_le_bytes());
        rest.extend(&body);
        if self.bin > 0 {
            rest.extend((self.bin as u32).to_le_bytes());
            rest.extend(0x004e_4942u32.to_le_bytes());
            rest.extend(vec![0u8; self.bin]);
        }
        let mut out = Vec::new();
        out.extend(self.magic);
        out.extend(self.version.to_le_bytes());
        out.extend(
            self.declared_total
                .unwrap_or((12 + rest.len()) as u32)
                .to_le_bytes(),
        );
        out.extend(rest);
        out
    }
}

const VRM: &str = r#""extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}}"#;

fn glb_of(extra: &str) -> Glb {
    Glb::new(&format!(r#"{{"asset":{{"version":"2.0"}},{VRM}{extra}}}"#))
}

fn model(title: &str, bin: usize) -> Vec<u8> {
    let mut g = Glb::new(&format!(
        r#"{{"asset":{{"version":"2.0"}},"extensionsUsed":["VRMC_vrm"],"extensions":{{"VRMC_vrm":{{"specVersion":"1.0","meta":{{"name":"{title}"}}}}}}}}"#
    ));
    g.bin = bin;
    g.bytes()
}

/// A model of exactly `total` bytes.
fn model_of_size(total: usize) -> Vec<u8> {
    let base = model("sized", 0).len();
    let bin = total - base - 8;
    let out = model("sized", bin);
    assert_eq!(out.len(), total);
    out
}

fn seed_file(dir: &Path, name: &str, bytes: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
}

struct Rig {
    dir: tempfile::TempDir,
    models: PathBuf,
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

    fn incoming(&self) -> Vec<String> {
        self.ls()
            .into_iter()
            .filter(|n| n.starts_with(".incoming-"))
            .collect()
    }

    fn stored(&self) -> Vec<String> {
        self.ls()
            .into_iter()
            .filter(|n| !n.starts_with(".incoming-"))
            .collect()
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.models.join(name)).unwrap()
    }
}

async fn rig(seed: &[(&str, Vec<u8>)], applied: &str) -> Rig {
    rig_with(
        seed,
        applied,
        ModelLimits::default(),
        None,
        Timeouts::default(),
    )
    .await
}

async fn rig_limits(seed: &[(&str, Vec<u8>)], limits: ModelLimits) -> Rig {
    rig_with(seed, "", limits, None, Timeouts::default()).await
}

/// A server over a fresh temporary directory whose model folder holds `seed`, whose applied model is `applied` (empty for none), with
/// the given limits, store and timeouts.
async fn rig_with(
    seed: &[(&str, Vec<u8>)],
    applied: &str,
    limits: ModelLimits,
    store: Option<Box<dyn FnOnce(PathBuf) -> ModelStore>>,
    timeouts: Timeouts,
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
    let mut app = build_app(
        open_store(dir.path(), Some(TOKEN)),
        ui,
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
        timeouts,
    })
    .await
    .unwrap();
    Rig {
        models: folder,
        port: listeners.full_addr.port(),
        lan: listeners.lan_addr.port(),
        app,
        _listeners: listeners,
        dir,
    }
}

fn names(r: &Resp) -> Vec<String> {
    r.names().into_iter().filter(|n| n != "date").collect()
}

fn json(r: &Resp) -> Value {
    serde_json::from_slice(&r.body).unwrap_or_else(|e| panic!("{e}: {}", r.text()))
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

/// A whole upload on its own connection: the body is sent with its `Content-Length` and the connection closes after the answer.
async fn up(r: &Rig, query: &str, body: &[u8]) -> Resp {
    let auth = bearer();
    raw(
        r.port,
        "POST",
        &format!("/avatar/models{query}"),
        &[("Authorization", &auth)],
        body,
    )
    .await
}

/// A connection with an upload's request head sent and its body to be written by the test: `length` is the `Content-Length`, and
/// `None` makes the body chunked.
struct Open {
    s: TcpStream,
    chunked: bool,
}

async fn open(r: &Rig, query: &str, headers: &[(&str, &str)], length: Option<usize>) -> Open {
    let mut t = format!("POST /avatar/models{query} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        t += &format!("Host: 127.0.0.1:{}\r\n", r.port);
    }
    for (k, v) in headers {
        t += &format!("{k}: {v}\r\n");
    }
    match length {
        Some(n) => t += &format!("Content-Length: {n}\r\n"),
        None => t += "Transfer-Encoding: chunked\r\n",
    }
    t += "\r\n";
    let mut s = TcpStream::connect(("127.0.0.1", r.port)).await.unwrap();
    s.write_all(t.as_bytes()).await.unwrap();
    Open {
        s,
        chunked: length.is_none(),
    }
}

impl Open {
    async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.chunked {
            self.s
                .write_all(format!("{:x}\r\n", bytes.len()).as_bytes())
                .await?;
            self.s.write_all(bytes).await?;
            self.s.write_all(b"\r\n").await
        } else {
            self.s.write_all(bytes).await
        }
    }

    async fn finish(&mut self) {
        if self.chunked {
            self.s.write_all(b"0\r\n\r\n").await.unwrap();
        }
    }

    /// The answer, without waiting for the connection to close.
    async fn answer(&mut self) -> Resp {
        read_response(&mut self.s).await
    }
}

/// An authorised upload of `length` bytes with its first `sent` bytes written.
async fn open_authorised(r: &Rig, query: &str, whole: &[u8], sent: usize) -> Open {
    let auth = bearer();
    let mut o = open(r, query, &[("Authorization", &auth)], Some(whole.len())).await;
    o.write(&whole[..sent]).await.unwrap();
    o
}

/// The answer to a request whose body never finishes (100 bytes of the declared length): it must come without the rest.
async fn answers(
    r: &Rig,
    query: &str,
    headers: &[(&str, &str)],
    length: usize,
    auth: bool,
) -> Resp {
    let a = bearer();
    let mut h = headers.to_vec();
    if auth {
        h.push(("Authorization", &a));
    }
    let mut o = open(r, query, &h, Some(length)).await;
    o.write(&[1u8; 100]).await.unwrap();
    let x = o.answer().await;
    // The Host and Origin guards answer before the route, whose body the connection has not been given (DASH-HOST-005).
    if x.status != 403 {
        assert_eq!(
            x.header("connection").as_deref(),
            Some("close"),
            "{}",
            x.head
        );
    }
    x
}

const HEAD_BYTES: usize = 1024;

/// An upload held mid-body: the head is sent, its temporary file exists, and the rest of the body is never sent until the caller says.
async fn hold(r: &Rig, name: &str) -> (Open, Vec<u8>) {
    let whole = model(name, 4096);
    let o = open_authorised(r, &format!("?name={name}.vrm"), &whole, HEAD_BYTES).await;
    eventually("the held upload never opened its temporary file", || {
        !r.incoming().is_empty()
    })
    .await;
    assert_eq!(r.incoming().len(), 1);
    (o, whole)
}

async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < Duration::from_secs(15), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// ------------------------------------------------------------------------------------------------------------------ the gate

// @spec DASH-AV-MDL-015
#[tokio::test]
async fn post_is_a_404_on_the_lan_listener_and_stores_nothing_and_is_served_on_the_full_surface() {
    let r = rig(&[], "").await;
    let auth = bearer();
    let lan = raw(
        r.lan,
        "POST",
        "/avatar/models?name=Aiko.vrm",
        &[("Authorization", &auth)],
        &model("a", 8),
    )
    .await;
    assert_eq!(lan.status, 404);
    assert!(r.ls().is_empty());
    assert_eq!(up(&r, "?name=Aiko.vrm", &model("a", 8)).await.status, 201);
}

// @spec DASH-AV-MDL-016, DSRV-RTE-091
#[tokio::test]
async fn an_upload_passes_the_gate_with_the_model_routes_json_refusal_and_a_foreign_origin_is_refused()
 {
    let r = rig(&[], "").await;
    for headers in [
        vec![],
        vec![(
            "Authorization",
            "Bearer wrong-wrong-wrong-wrong-wrong-wrong-0",
        )],
    ] {
        let x = raw(
            r.port,
            "POST",
            "/avatar/models?name=A.vrm",
            &headers,
            &model("a", 8),
        )
        .await;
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
        assert_eq!(x.header("connection").as_deref(), Some("close"));
        assert_eq!(
            x.text(),
            r#"{"ok":false,"detail":"the control token is missing or wrong"}"#
        );
    }
    let auth = bearer();
    for origin in ["http://evil.example", "null", "not a url"] {
        let x = raw(
            r.port,
            "POST",
            "/avatar/models?name=B.vrm",
            &[("Authorization", &auth), ("Origin", origin)],
            &model("b", 8),
        )
        .await;
        assert_eq!(x.status, 403, "{origin}");
    }
    assert!(r.ls().is_empty());
    let same = format!("http://127.0.0.1:{}", r.port);
    let ok = raw(
        r.port,
        "POST",
        "/avatar/models?name=C.vrm",
        &[("Authorization", &auth), ("Origin", &same)],
        &model("c", 8),
    )
    .await;
    assert_eq!(ok.status, 201);
}

// ---------------------------------------------------------------------------------------------------------- the order of the refusals

// @spec DASH-AV-MDL-017, DSRV-RTE-099, DSRV-RTE-100, DSRV-HTTP-001
#[tokio::test]
async fn the_checks_run_in_order_each_answering_alone_before_the_body_with_the_connection_closed() {
    let limits = ModelLimits {
        max_bytes: 1024 * 1024,
        ..ModelLimits::default()
    };
    let r = rig_with(
        &[("Aiko.vrm", model("a", 8))],
        "",
        limits,
        None,
        Timeouts::default(),
    )
    .await;
    let big = 2 * 1024 * 1024;
    let small = 500usize;
    let x = answers(
        &r,
        "?name=A.vrm",
        &[("Host", "evil.example"), ("Origin", "http://evil.example")],
        big,
        false,
    )
    .await;
    assert_eq!(x.status, 403, "Host before Origin, token, size");
    let x = answers(
        &r,
        "?name=A.vrm",
        &[("Origin", "http://evil.example")],
        big,
        false,
    )
    .await;
    assert_eq!(x.status, 403, "Origin before token, size");
    let x = answers(&r, "?name=A.vrm", &[], big, false).await;
    assert_eq!(x.status, 401, "token before size and name");
    let x = answers(&r, "", &[], big, true).await;
    assert_eq!(x.status, 413, "size before name");
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"the file is over 1048576 bytes, dashboard.models.max_bytes"}"#
    );
    assert_eq!(
        names(&x),
        [
            "content-type",
            "cache-control",
            "connection",
            "content-length"
        ]
    );
    let x = answers(&r, "", &[], small, true).await;
    assert_eq!(x.status, 400, "name");
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"the name query is required"}"#
    );
    let (slot, whole) = hold(&r, "Slot").await;
    let x = answers(&r, "?name=Other.vrm", &[], small, true).await;
    assert_eq!(x.status, 409, "slot");
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"another upload is running"}"#
    );
    let x = answers(&r, "?name=Aiko.vrm", &[], small, true).await;
    assert_eq!(x.status, 409, "slot before collision");
    assert!(json(&x).get("name").is_none());
    assert_eq!(
        answers(&r, "", &[], small, true).await.status,
        400,
        "name before slot"
    );
    drop(slot); // the client leaves: the slot is free again
    eventually("the dropped upload's temporary file stayed", || {
        r.incoming().is_empty()
    })
    .await;
    let x = answers(&r, "?name=aiko.vrm", &[], small, true).await;
    assert_eq!(x.status, 409, "collision");
    assert_eq!(json(&x)["name"], "Aiko.vrm");
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"a model of that name is stored; replace=1 replaces it","name":"Aiko.vrm"}"#
    );
    drop(whole);
}

// @spec DSRV-RTE-099
#[tokio::test]
async fn a_content_length_that_is_not_a_byte_count_is_400_and_the_name_and_replace_are_read_as_url_search_params_reads_them()
 {
    let r = rig(&[("Aiko.vrm", model("a", 8))], "").await;
    let auth = bearer();
    // 2^53 + 1 is no safe integer: `Number(header)` gives 2^53.
    let mut o = open(
        &r,
        "?name=X.vrm",
        &[("Authorization", &auth)],
        Some(9_007_199_254_740_993),
    )
    .await;
    let x = o.answer().await;
    assert_eq!(x.status, 400);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"Content-Length is not a byte count"}"#
    );
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    let model_bytes = model("n", 8);
    // The first `name` wins, `+` is a space, and an empty first `name` is no name.
    let x = up(&r, "?name=my+model&name=other", &model_bytes).await;
    assert_eq!(x.status, 201, "{}", x.text());
    assert_eq!(json(&x)["model"]["name"], "my model.vrm");
    let x = up(&r, "?name=&name=Second.vrm", &model_bytes).await;
    assert_eq!(x.status, 400);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"the name query is required"}"#
    );
    // Only a first `replace` equal to `1` replaces.
    assert_eq!(
        up(&r, "?name=Aiko.vrm&replace=true", &model_bytes)
            .await
            .status,
        409
    );
    assert_eq!(
        up(&r, "?name=Aiko.vrm&replace=0&replace=1", &model_bytes)
            .await
            .status,
        409
    );
    assert_eq!(
        up(&r, "?name=Aiko.vrm&replace=1&replace=0", &model_bytes)
            .await
            .status,
        201
    );
    assert_eq!(r.read("Aiko.vrm"), model_bytes);
}

// @spec DASH-AV-MDL-017, DASH-AV-MDL-020, DSRV-RTE-099
#[tokio::test]
async fn a_collision_is_judged_before_a_limit() {
    let limits = ModelLimits {
        max_models: 3,
        ..ModelLimits::default()
    };
    let seed: Vec<(String, Vec<u8>)> = (0..3)
        .map(|i| (format!("m{i:02}.vrm"), model(&i.to_string(), 8)))
        .collect();
    let seed: Vec<(&str, Vec<u8>)> = seed.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let r = rig_limits(&seed, limits).await;
    let x = up(&r, "?name=m00.vrm", &model("again", 8)).await;
    assert_eq!(x.status, 409);
    assert_eq!(
        json(&x)["name"],
        "m00.vrm",
        "the collision answer, not the limit one"
    );
}

// @spec DASH-AV-MDL-018, DSRV-RTE-099
#[tokio::test]
async fn the_stored_name_is_the_one_the_derivation_gives() {
    let r = rig(&[], "").await;
    let long = format!("{}.vrm", "x".repeat(100));
    let want_long = format!("{}.vrm", "x".repeat(76));
    let cases: Vec<(String, String)> = vec![
        ("Aiko.vrm".into(), "Aiko.vrm".into()),
        ("my%20model.VRM".into(), "my model.vrm".into()),
        ("a%2Fb%2FDeep.vrm".into(), "Deep.vrm".into()),
        ("..%2F..%2Fetc%2Fpasswd".into(), "passwd.vrm".into()),
        ("noext".into(), "noext.vrm".into()),
        ("h%C3%A9llo.vrm".into(), "h_llo.vrm".into()),
        ("__x.vrm".into(), "x.vrm".into()),
        (".vrm".into(), "model.vrm".into()),
        (long, want_long),
    ];
    for (input, expected) in cases {
        let x = up(&r, &format!("?name={input}&replace=1"), &model("n", 8)).await;
        assert_eq!(x.status, 201, "{input}: {}", x.text());
        assert_eq!(json(&x)["model"]["name"], expected, "{input}");
    }
}

// @spec DASH-AV-MDL-019, DSRV-RTE-104
#[tokio::test]
async fn a_stored_name_without_replace_is_409_naming_the_stored_model_and_with_replace_the_file_keeps_its_name()
 {
    let r = rig(&[("Aiko.vrm", model("old", 8))], "").await;
    let x = up(&r, "?name=AIKO.vrm", &model("new", 8)).await;
    assert_eq!(x.status, 409);
    assert_eq!(json(&x)["ok"], false);
    assert_eq!(json(&x)["name"], "Aiko.vrm");
    assert_eq!(r.read("Aiko.vrm"), model("old", 8));
    assert_eq!(r.ls(), ["Aiko.vrm"]);
    let x = up(&r, "?name=AIKO.vrm&replace=1", &model("new", 8)).await;
    assert_eq!(x.status, 201);
    assert_eq!(json(&x)["model"]["name"], "Aiko.vrm");
    assert_eq!(r.ls(), ["Aiko.vrm"], "no second file in another case");
    assert_eq!(r.read("Aiko.vrm"), model("new", 8));
}

// ------------------------------------------------------------------------------------------------------------------- the limits

// @spec DASH-AV-MDL-020, DSRV-RTE-099, DSRV-RTE-104
#[tokio::test]
async fn the_model_count_refuses_a_new_name_with_409_and_no_name_and_a_replace_still_goes_through()
{
    let limits = ModelLimits {
        max_models: 3,
        ..ModelLimits::default()
    };
    let seed: Vec<(String, Vec<u8>)> = (0..3)
        .map(|i| (format!("m{i:02}.vrm"), model(&i.to_string(), 8)))
        .collect();
    let seed: Vec<(&str, Vec<u8>)> = seed.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let r = rig_limits(&seed, limits).await;
    let x = up(&r, "?name=extra.vrm", &model("x", 8)).await;
    assert_eq!(x.status, 409);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"3 models are stored, the most the store holds; delete one first"}"#
    );
    assert_eq!(r.ls().len(), 3);
    assert_eq!(
        up(&r, "?name=m01.vrm&replace=1", &model("again", 8))
            .await
            .status,
        201
    );
    assert_eq!(r.ls().len(), 3);
}

// @spec DASH-AV-MDL-020, DSRV-RTE-099, DSRV-RTE-104
#[tokio::test]
async fn the_total_of_stored_bytes_refuses_an_upload_a_replace_is_judged_by_the_total_it_leaves_and_a_chunked_body_is_checked_at_its_end()
 {
    let big = model("big", 2000);
    let small = model("small", 8);
    let limits = ModelLimits {
        max_total_bytes: (big.len() + small.len() + 100) as u64,
        ..ModelLimits::default()
    };
    let r = rig_limits(&[("Big.vrm", big.clone()), ("Small.vrm", small)], limits).await;
    let bytes = model_of_size(400);
    let x = up(&r, "?name=New.vrm", &bytes).await;
    assert_eq!(
        x.status, 409,
        "the declared size pushes the total past the limit"
    );
    assert_eq!(
        x.text(),
        format!(
            r#"{{"ok":false,"detail":"the stored models would total more than {} bytes; delete one first"}}"#,
            limits.max_total_bytes
        )
    );
    assert_eq!(r.ls(), ["Big.vrm", "Small.vrm"]);
    // A chunked body declares nothing: it is refused at its end, with its temporary file removed.
    let auth = bearer();
    let mut o = open(
        &r,
        "?name=Late.vrm",
        &[("Authorization", &auth), ("Connection", "close")],
        None,
    )
    .await;
    o.write(&bytes).await.unwrap();
    o.finish().await;
    let x = o.answer().await;
    assert_eq!(
        x.status, 409,
        "no Content-Length: refused at the end of the body"
    );
    assert!(r.incoming().is_empty());
    assert!(!r.ls().contains(&"Late.vrm".to_string()));
    // Replacing the big file leaves a small total.
    let x = up(&r, "?name=Big.vrm&replace=1", &bytes).await;
    assert_eq!(x.status, 201, "{}", x.text());
}

// @spec DASH-AV-MDL-021, DSRV-RTE-101, DSRV-RTE-102
#[tokio::test]
async fn a_body_over_max_bytes_is_cut_at_the_first_byte_over_with_413_and_a_temporary_file_removed_with_or_without_a_content_length()
 {
    let exact = model_of_size(4096);
    let limits = ModelLimits {
        max_bytes: 4096,
        ..ModelLimits::default()
    };
    let r = rig_limits(&[], limits).await;
    let x = up(&r, "?name=Exact.vrm", &exact).await;
    assert_eq!(
        x.status,
        201,
        "a body of exactly the cap is accepted: {}",
        x.text()
    );
    // A head that declares a large JSON chunk is never judged, so only the cap can cut the body.
    let mut endless = glb_of("");
    endless.declared_json = Some(2 * 1024 * 1024);
    let head = endless.bytes();
    let auth = bearer();
    let mut o = open(&r, "?name=Over.vrm", &[("Authorization", &auth)], None).await;
    o.write(&head[..100]).await.unwrap();
    o.write(&[0u8; 2048]).await.unwrap();
    o.write(&[0u8; 2048]).await.unwrap();
    let x = o.answer().await;
    assert_eq!(x.status, 413);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"the file is over 4096 bytes, dashboard.models.max_bytes"}"#
    );
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    assert_eq!(r.stored(), ["Exact.vrm"]);
    assert!(r.incoming().is_empty(), "removed before the answer");
    let declared = up(&r, "?name=Over2.vrm", &model_of_size(4100)).await;
    assert_eq!(declared.status, 413);
    assert_eq!(r.stored(), ["Exact.vrm"]);
    // The slot is free again.
    assert_eq!(up(&r, "?name=Next.vrm", &model("n", 8)).await.status, 201);
}

// @spec DASH-AV-MDL-021, DSRV-RTE-101
#[tokio::test]
async fn a_header_whose_total_passes_max_bytes_is_refused_413_as_soon_as_the_head_is_read() {
    let limits = ModelLimits {
        max_bytes: 4096,
        ..ModelLimits::default()
    };
    let r = rig_limits(&[], limits).await;
    let mut g = glb_of("");
    g.declared_total = Some(100_000);
    let head = g.bytes();
    let auth = bearer();
    let mut o = open(&r, "?name=Huge.vrm", &[("Authorization", &auth)], None).await;
    o.write(&head).await.unwrap(); // the head only: the rest is never sent
    let x = o.answer().await;
    assert_eq!(x.status, 413);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"the header says 100000 bytes, over dashboard.models.max_bytes"}"#
    );
    assert!(r.ls().is_empty());
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free after the 413"
    );
}

// ----------------------------------------------------------------------------------------------------------------- the stream

// @spec DSRV-RTE-101
#[tokio::test]
async fn the_body_is_written_to_an_incoming_file_as_it_arrives_and_the_stored_file_equals_what_was_sent()
 {
    let whole = model_of_size(256 * 1024);
    let r = rig(&[], "").await;
    let mut o = open_authorised(&r, "?name=Large.vrm", &whole, HEAD_BYTES).await;
    eventually("no temporary file", || !r.incoming().is_empty()).await;
    let name = r.incoming()[0].clone();
    assert!(
        name.len() == ".incoming-".len() + 16
            && name[".incoming-".len()..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit()),
        "{name}"
    );
    // The file holds the head, then each chunk as it is sent, before the body is whole.
    let mut at = HEAD_BYTES;
    let pieces: Vec<&[u8]> = whole[HEAD_BYTES..].chunks(32 * 1024).collect();
    for (i, piece) in pieces.iter().enumerate() {
        o.write(piece).await.unwrap();
        at += piece.len();
        if i + 1 == pieces.len() {
            break; // the last chunk completes the body, and the file is committed and its temporary name removed
        }
        let path = r.models.join(&name);
        eventually("a chunk never reached the file", || {
            std::fs::metadata(&path).is_ok_and(|m| m.len() as usize == at)
        })
        .await;
    }
    let x = o.answer().await;
    assert_eq!(x.status, 201, "{}", x.text());
    assert_eq!(r.read("Large.vrm"), whole);
    assert!(r.incoming().is_empty());
}

// @spec DSRV-RTE-101, DASH-AV-MDL-023
#[tokio::test]
async fn an_upload_that_sends_no_byte_for_the_idle_limit_is_408_with_its_file_removed_and_its_slot_freed()
 {
    let limits = ModelLimits {
        idle: Duration::from_millis(300),
        ..ModelLimits::default()
    };
    let r = rig_limits(&[], limits).await;
    let (mut o, _whole) = hold(&r, "Slow").await;
    let x = o.answer().await;
    assert_eq!(x.status, 408);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"no byte arrived for 30 s"}"#
    );
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    assert!(r.incoming().is_empty());
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free"
    );
}

// @spec DASH-AV-MDL-025, DSRV-RTE-101, DSRV-RTE-102
#[tokio::test]
async fn a_bad_head_is_400_with_the_judges_text_as_soon_as_it_is_read_with_the_file_removed_and_the_connection_closed()
 {
    let r = rig(&[], "").await;
    let mut magic = glb_of("");
    magic.magic = b"gltf";
    let mut version = glb_of("");
    version.version = 1;
    let mut chunk = glb_of("");
    chunk.chunk_type = 0x004e_4942;
    let mut over = Glb::new("{}");
    over.declared_json = Some(16 * 1024 * 1024 + 4);
    let invalid = Glb::new("{nope");
    let cases: Vec<(&str, Glb, &str)> = vec![
        ("magic", magic, "not a glTF binary: the magic is not glTF"),
        ("version", version, "the glTF version is not 2"),
        ("chunk", chunk, "the first chunk is not the JSON chunk"),
        ("over 16 MiB", over, "the JSON chunk is over 16 MiB"),
        ("invalid", invalid, "the JSON chunk does not parse"),
        (
            "no vrm",
            Glb::new(r#"{"asset":{"version":"2.0"}}"#),
            "no VRMC_vrm or VRM extension is listed in extensionsUsed with its object present",
        ),
        (
            "listed but absent",
            Glb::new(r#"{"extensionsUsed":["VRMC_vrm"],"extensions":{}}"#),
            "no VRMC_vrm or VRM extension is listed in extensionsUsed with its object present",
        ),
        (
            "required",
            glb_of(r#","extensionsRequired":["KHR_materials_clearcoat"]"#),
            "extensionsRequired names KHR_materials_clearcoat, which the renderer does not load",
        ),
        (
            "draco",
            Glb::new(
                r#"{"extensionsUsed":["VRMC_vrm","KHR_draco_mesh_compression"],"extensions":{"VRMC_vrm":{}}}"#,
            ),
            "KHR_draco_mesh_compression is not loaded: the renderer bundles no decoder for it",
        ),
        (
            "external buffer",
            glb_of(r#","buffers":[{"byteLength":8,"uri":"file:///etc/passwd"}]"#),
            "a buffer refers to a file outside the model",
        ),
        (
            "relative image",
            glb_of(r#","images":[{"uri":"../t.png"}]"#),
            "a image refers to a file outside the model",
        ),
    ];
    let auth = bearer();
    for (why, g, detail) in cases {
        let head = g.bytes();
        let mut o = open(&r, "?name=Bad.vrm", &[("Authorization", &auth)], None).await;
        o.write(&head[..head.len().min(64 * 1024)]).await.unwrap();
        let x = o.answer().await;
        assert_eq!(x.status, 400, "{why}");
        assert_eq!(
            x.text(),
            format!(r#"{{"ok":false,"detail":"{detail}"}}"#),
            "{why}"
        );
        assert_eq!(x.header("connection").as_deref(), Some("close"), "{why}");
        assert!(r.ls().is_empty(), "{why}: nothing left behind");
    }
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free after the 400"
    );
}

// @spec DASH-AV-MDL-026, DASH-AV-MDL-025
#[tokio::test]
async fn every_supported_extension_may_be_required_and_embedded_data_uris_are_stored() {
    let supported = r#"["VRM","VRMC_vrm","VRMC_springBone","VRMC_node_constraint","VRMC_materials_mtoon","VRMC_materials_hdr_emissiveMultiplier","KHR_materials_unlit","KHR_materials_emissive_strength","KHR_texture_transform","KHR_mesh_quantization","EXT_texture_webp"]"#;
    let r = rig(&[], "").await;
    let g = Glb::new(&format!(
        r#"{{"extensionsUsed":{supported},"extensionsRequired":{supported},"extensions":{{"VRMC_vrm":{{}}}},"buffers":[{{"byteLength":8}},{{"byteLength":1,"uri":"data:application/octet-stream;base64,AA=="}}]}}"#
    ));
    assert_eq!(up(&r, "?name=All.vrm", &g.bytes()).await.status, 201);
}

// @spec DASH-AV-MDL-027, DSRV-RTE-101
#[tokio::test]
async fn a_body_shorter_or_longer_than_the_headers_total_and_one_that_ends_inside_its_head_are_400_with_nothing_stored()
 {
    let r = rig(&[], "").await;
    let whole = model("len", 64);
    let short = &whole[..whole.len() - 4];
    let x = up(&r, "?name=Short.vrm", short).await;
    assert_eq!(x.status, 400);
    assert_eq!(
        x.text(),
        format!(
            r#"{{"ok":false,"detail":"the body is {} bytes; its glTF header says {}"}}"#,
            short.len(),
            whole.len()
        )
    );
    let mut long = whole.clone();
    long.extend([0u8; 8]);
    let x = up(&r, "?name=Long.vrm", &long).await;
    assert_eq!(x.status, 400);
    assert!(
        x.text()
            .contains(&format!("the body is {} bytes", long.len()))
    );
    // Chunked, and no byte at all, and a body that ends inside the head.
    let auth = bearer();
    let mut o = open(&r, "?name=Short2.vrm", &[("Authorization", &auth)], None).await;
    o.write(short).await.unwrap();
    o.finish().await;
    assert_eq!(o.answer().await.status, 400);
    let empty = up(&r, "?name=Empty.vrm", b"").await;
    assert_eq!(empty.status, 400);
    assert_eq!(
        empty.text(),
        r#"{"ok":false,"detail":"the body ends before its glTF head is complete"}"#
    );
    let x = up(&r, "?name=Cut.vrm", &whole[..16]).await;
    assert_eq!(x.text(), empty.text());
    assert!(r.ls().is_empty());
    assert_eq!(up(&r, "?name=Exact.vrm", &whole).await.status, 201);
}

// ------------------------------------------------------------------------------------------------------------------- the commit

// @spec DASH-AV-MDL-028, DASH-AV-MDL-019, DSRV-RTE-104
#[tokio::test]
async fn a_name_stored_while_the_body_streams_is_409_at_the_first_recheck_without_replace_the_file_is_linked_and_with_replace_it_is_renamed()
 {
    let r = rig(&[], "").await;
    let (mut held, whole) = hold(&r, "Race").await;
    std::fs::write(r.models.join("Race.vrm"), "taken by hand").unwrap(); // the derived name appears while the body streams
    held.write(&whole[HEAD_BYTES..]).await.unwrap();
    let x = held.answer().await;
    assert_eq!(x.status, 409);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"a model of that name is stored; replace=1 replaces it","name":"Race.vrm"}"#
    );
    assert_eq!(
        std::fs::read_to_string(r.models.join("Race.vrm")).unwrap(),
        "taken by hand"
    );
    assert_eq!(r.ls(), ["Race.vrm"], "the temporary file is removed");
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free after the 409"
    );

    assert_eq!(
        up(&r, "?name=Fresh.vrm", &model("fresh", 8)).await.status,
        201
    );
    let meta = |n: &str| std::fs::metadata(r.models.join(n)).unwrap();
    use std::os::unix::fs::MetadataExt;
    assert_eq!(meta("Fresh.vrm").nlink(), 1, "the temporary name is gone");
    let before = meta("Fresh.vrm").ino();
    assert_eq!(
        up(&r, "?name=Fresh.vrm&replace=1", &model("fresher", 8))
            .await
            .status,
        201
    );
    assert_ne!(meta("Fresh.vrm").ino(), before, "a new file took the name");
    assert_eq!(r.read("Fresh.vrm"), model("fresher", 8));
    assert!(r.incoming().is_empty());
}

// @spec DASH-AV-MDL-028, DASH-AV-MDL-019, DSRV-RTE-104
#[tokio::test]
async fn a_directory_a_symbolic_link_and_an_upper_case_extension_holding_the_derived_name_are_409_naming_it_never_500()
 {
    let r = rig(&[("Up.VRM", model("upper", 8))], "").await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("target.vrm"), model("t", 8)).unwrap();
    std::fs::create_dir(r.models.join("Dir.vrm")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("target.vrm"), r.models.join("Link.vrm"))
        .unwrap();
    for (query, derived) in [
        ("Dir.vrm", "Dir.vrm"),
        ("Link.vrm", "Link.vrm"),
        ("up.vrm", "up.vrm"),
    ] {
        let x = up(&r, &format!("?name={query}"), &model(query, 8)).await;
        assert_eq!(x.status, 409, "{query}: {}", x.text());
        assert_eq!(json(&x)["ok"], false);
        assert_eq!(json(&x)["name"], derived, "{query}");
        assert!(r.incoming().is_empty(), "{query}: temporary file removed");
    }
    assert_eq!(
        r.ls(),
        ["Dir.vrm", "Link.vrm", "Up.VRM"],
        "nothing was written or replaced"
    );
    assert_eq!(r.read("Up.VRM"), model("upper", 8));
    assert_eq!(
        std::fs::read(outside.path().join("target.vrm")).unwrap(),
        model("t", 8)
    );
}

// @spec DASH-AV-MDL-029, DSRV-RTE-104
#[tokio::test]
async fn a_stored_upload_is_201_with_the_members_in_node_order_and_the_entry_the_listing_builds() {
    let r = rig(&[], "").await;
    let x = up(&r, "?name=Aiko.vrm", &model("a", 8)).await;
    assert_eq!(x.status, 201);
    assert_eq!(names(&x)[..2], ["content-type", "cache-control"]);
    let text = x.text();
    assert!(
        text.starts_with(r#"{"ok":true,"model":{"name":"Aiko.vrm","bytes":"#),
        "{text}"
    );
    let listing = json(&get(r.port, "/avatar/models").await);
    assert_eq!(json(&x)["model"], listing["models"][0]);
    // The file is served and the new model is not applied.
    assert_eq!(
        get(r.port, "/avatar/models/Aiko.vrm").await.body,
        model("a", 8)
    );
    assert_eq!(listing["active"], Value::Null);
}

// @spec DASH-AV-MDL-029, DSRV-RTE-105
#[tokio::test]
async fn a_write_failure_is_500_with_the_error_code_and_a_full_disk_507_with_no_temporary_file() {
    // The write seam fails the first chunk with ENOSPC, the error a full disk gives: the head is good, so the write is reached.
    let full = Arc::new(AtomicBool::new(true));
    let flag = full.clone();
    let make: Box<dyn FnOnce(PathBuf) -> ModelStore> = Box::new(move |folder| {
        ModelStore::new(folder).with_write_fault(Arc::new(move || {
            flag.load(Ordering::SeqCst)
                .then(|| io::Error::from_raw_os_error(libc::ENOSPC))
        }))
    });
    let r = rig_with(
        &[],
        "",
        ModelLimits::default(),
        Some(make),
        Timeouts::default(),
    )
    .await;
    let x = up(&r, "?name=Full.vrm", &model("f", 8)).await;
    assert_eq!(x.status, 507);
    assert_eq!(x.text(), r#"{"ok":false,"detail":"ENOSPC"}"#);
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    assert!(r.ls().is_empty(), "no file and no temporary file");
    full.store(false, Ordering::SeqCst);
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free"
    );

    // An error with no name of its own is `the write failed`.
    let make: Box<dyn FnOnce(PathBuf) -> ModelStore> = Box::new(|folder| {
        ModelStore::new(folder).with_write_fault(Arc::new(|| Some(io::Error::other("odd"))))
    });
    let r = rig_with(
        &[],
        "",
        ModelLimits::default(),
        Some(make),
        Timeouts::default(),
    )
    .await;
    let x = up(&r, "?name=Odd.vrm", &model("o", 8)).await;
    assert_eq!(x.status, 500);
    assert_eq!(x.text(), r#"{"ok":false,"detail":"the write failed"}"#);
    assert!(r.ls().is_empty());
}

// @spec DASH-AV-MDL-029, DSRV-RTE-105
#[tokio::test]
async fn a_folder_that_cannot_be_written_is_500_with_the_error_code_and_not_its_path() {
    if unsafe { libc::geteuid() } == 0 {
        return; // root ignores the permission bits
    }
    let r = rig(&[], "").await;
    assert_eq!(up(&r, "?name=First.vrm", &model("a", 8)).await.status, 201);
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o555)).unwrap();
    let x = up(&r, "?name=Other.vrm", &model("o", 8)).await;
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(x.status, 500);
    assert_eq!(x.text(), r#"{"ok":false,"detail":"EACCES"}"#);
    assert!(!x.text().contains(r.dir.path().to_str().unwrap()));
    assert_eq!(r.ls(), ["First.vrm"]);
}

// @spec DASH-AV-MDL-030, DSRV-RTE-100, DSRV-RTE-103
#[tokio::test]
async fn a_client_that_drops_the_connection_mid_upload_leaves_no_temporary_file_and_frees_the_slot()
{
    let r = rig(&[], "").await;
    let (held, _whole) = hold(&r, "Drop").await;
    drop(held);
    eventually("the dropped upload's temporary file stayed", || {
        r.incoming().is_empty()
    })
    .await;
    assert!(r.ls().is_empty());
    assert_eq!(
        up(&r, "?name=After.vrm", &model("after", 8)).await.status,
        201
    );
}

// @spec DASH-AV-MDL-032, DASH-AV-AVR-027
#[tokio::test]
async fn a_stored_upload_changes_no_setting_and_does_not_select_the_model_and_a_replace_of_the_applied_one_follows_its_new_file()
 {
    let r = rig(&[("Old.vrm", model("old", 8))], "Old.vrm").await;
    let settings = std::fs::read_dir(r.dir.path()).unwrap().count();
    assert_eq!(up(&r, "?name=New.vrm", &model("new", 8)).await.status, 201);
    assert_eq!(std::fs::read_dir(r.dir.path()).unwrap().count(), settings);
    let listing = json(&get(r.port, "/avatar/models").await);
    assert_eq!(listing["active"], "Old.vrm");
    assert_eq!(get(r.port, "/avatar/model").await.body, model("old", 8));
    // A replace of the applied model's file: the applied view takes the new version.
    let before = r.app.models.applied.get().model.unwrap();
    let x = up(&r, "?name=Old.vrm&replace=1", &model("newer", 16)).await;
    assert_eq!(x.status, 201);
    assert_eq!(json(&x)["model"]["active"], true);
    let after = r.app.models.applied.get().model.unwrap();
    assert_eq!(after.name, before.name);
    assert_ne!(after.version, before.version);
    assert_eq!(get(r.port, "/avatar/model").await.body, model("newer", 16));
}

// @spec DSRV-RTE-103
#[tokio::test]
async fn an_upload_whose_client_leaves_after_the_body_is_whole_is_committed_and_one_that_leaves_before_is_not()
 {
    let r = rig(&[], "").await;
    let whole = model("gone", 64);
    // The applied view's lock is held, so the commit waits at its lock while the client leaves.
    let lock = r.app.models.applied.lock().await;
    let mut o = open_authorised(&r, "?name=Gone.vrm", &whole, whole.len()).await;
    eventually("the body never reached the file", || {
        r.incoming().first().is_some_and(|n| {
            std::fs::metadata(r.models.join(n)).is_ok_and(|m| m.len() as usize == whole.len())
        })
    })
    .await;
    o.s.shutdown().await.ok();
    drop(o); // the client leaves
    // The server's reactor has seen the close once it has answered a request made after it, on another connection.
    assert_eq!(get(r.port, "/avatar/models").await.status, 200);
    drop(lock);
    eventually("the upload of a client that left was not committed", || {
        r.models.join("Gone.vrm").exists()
    })
    .await;
    assert_eq!(r.read("Gone.vrm"), whole);
    eventually("the temporary file stayed", || r.incoming().is_empty()).await;
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free"
    );
}

// ------------------------------------------------------------------------------------------------------------- the close after an answer

// @spec DSRV-RTE-102, DSRV-HTTP-001, DSRV-HTTP-008, DASH-AV-MDL-038
#[tokio::test]
async fn an_answer_written_before_the_body_is_whole_closes_the_connection_after_a_bounded_discard()
{
    let timeouts = Timeouts {
        linger: Duration::from_secs(3),
        linger_bytes: 64 * 1024,
        ..Timeouts::default()
    };
    let r = rig_with(
        &[("Aiko.vrm", model("a", 8))],
        "",
        ModelLimits::default(),
        None,
        timeouts,
    )
    .await;
    let auth = bearer();
    // The name is stored, so the refusal (409) comes before any byte of the 8 MiB the request declares.
    let mut o = open(
        &r,
        "?name=Aiko.vrm",
        &[("Authorization", &auth)],
        Some(8 * 1024 * 1024),
    )
    .await;
    let x = o.answer().await;
    assert_eq!(x.status, 409);
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    assert!(x.header("keep-alive").is_none());
    // The client keeps sending past the bound; the server takes in a bounded amount and drops the connection, which the client sees
    // as the end of the stream or a reset, well before the discard's time limit.
    let chunk = vec![0u8; 16 * 1024];
    for _ in 0..8 {
        if o.s.write_all(&chunk).await.is_err() {
            break;
        }
    }
    let started = Instant::now();
    let mut sink = [0u8; 4096];
    loop {
        match tokio::time::timeout(Duration::from_secs(10), o.s.read(&mut sink)).await {
            Ok(Ok(n)) if n > 0 => {}
            Ok(_) => break,
            Err(_) => panic!("the server kept the connection open"),
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "closed after the byte bound, not the time limit"
    );
    assert_eq!(r.stored(), ["Aiko.vrm"]);
}

/// The three answers DASH-AV-MDL-038 names, each given in the middle of an upload's body.
#[derive(Clone, Copy, Debug)]
enum Refusal {
    /// `413` of DASH-AV-MDL-021: the declared length passes the cap.
    TooBig,
    /// `408` of DASH-AV-MDL-023: no byte for the idle limit.
    Idle,
    /// `400` of DASH-AV-MDL-024: the head of the file is not a glTF binary.
    BadHead,
}

impl Refusal {
    const ALL: [Refusal; 3] = [Refusal::TooBig, Refusal::Idle, Refusal::BadHead];

    fn status(self) -> u16 {
        match self {
            Refusal::TooBig => 413,
            Refusal::Idle => 408,
            Refusal::BadHead => 400,
        }
    }
}

/// A server under `timeouts` and an upload it has refused with `which` while the client still has body to send: the connection, its
/// answer read and checked to be written with `connection: close`.
async fn refused(which: Refusal, timeouts: Timeouts) -> (Rig, Open) {
    let limits = ModelLimits {
        max_bytes: 100_000,
        idle: Duration::from_millis(300),
        ..ModelLimits::default()
    };
    let r = rig_with(&[], "", limits, None, timeouts).await;
    let auth = bearer();
    let mut o = match which {
        Refusal::TooBig => {
            // The head declares 4 MiB, over the 100,000 byte cap, and no body byte is sent.
            open(
                &r,
                "?name=Big.vrm",
                &[("Authorization", &auth)],
                Some(4 << 20),
            )
            .await
        }
        Refusal::Idle => hold(&r, "Slow").await.0,
        Refusal::BadHead => {
            let mut bad = model("bad", 4096);
            bad[..4].copy_from_slice(b"gltf");
            let mut o = open(
                &r,
                "?name=Bad.vrm",
                &[("Authorization", &auth)],
                Some(90_000),
            )
            .await;
            o.write(&bad[..HEAD_BYTES]).await.unwrap();
            o
        }
    };
    let x = o.answer().await;
    assert_eq!(x.status, which.status(), "{which:?}: {}", x.text());
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    assert!(x.header("keep-alive").is_none());
    (r, o)
}

/// Writes `chunk` to `o` every `pause` until a write fails, which is the server having dropped the connection (the answer's end of the
/// stream, the server's shutdown of its write side, is not the drop: the server goes on discarding what the client sends until a
/// bound). Returns the time that took and the bytes written; a panic when no write failed within `within`.
async fn dropped_after(
    o: &mut Open,
    chunk: &[u8],
    pause: Duration,
    within: Duration,
) -> (Duration, usize) {
    let started = Instant::now();
    let mut sent = 0usize;
    let sending = async {
        loop {
            if o.s.write_all(chunk).await.is_err() {
                break;
            }
            sent += chunk.len();
            if !pause.is_zero() {
                tokio::time::sleep(pause).await;
            }
        }
    };
    tokio::time::timeout(within, sending)
        .await
        .unwrap_or_else(|_| panic!("the connection was still taking bytes after {within:?}"));
    (started.elapsed(), sent)
}

// @spec DASH-AV-MDL-038, DSRV-HTTP-008
#[tokio::test]
async fn the_bounds_of_the_discard_are_5_s_and_1_mib() {
    let t = Timeouts::default();
    assert_eq!(t.linger, Duration::from_secs(5));
    assert_eq!(t.linger_bytes, 1024 * 1024);
}

// @spec DASH-AV-MDL-038, DSRV-HTTP-008
#[tokio::test]
async fn an_upload_refused_with_413_408_or_400_is_dropped_when_the_time_bound_of_the_discard_ends_for_a_client_that_sends_little()
 {
    for which in Refusal::ALL {
        let timeouts = Timeouts {
            linger: Duration::from_millis(700),
            linger_bytes: usize::MAX,
            ..Timeouts::default()
        };
        let (_r, mut o) = refused(which, timeouts).await;
        let (took, sent) = dropped_after(
            &mut o,
            &[0u8; 1],
            Duration::from_millis(20),
            Duration::from_secs(20),
        )
        .await;
        assert!(
            took >= Duration::from_millis(500),
            "{which:?}: dropped after {took:?}, before the time bound of the discard"
        );
        assert!(sent < 1000, "{which:?}: {sent} bytes were taken in");
    }
}

// @spec DASH-AV-MDL-038, DSRV-HTTP-008
#[tokio::test]
async fn an_upload_refused_with_413_408_or_400_is_dropped_when_a_client_still_sending_passes_the_byte_bound_of_the_discard()
 {
    for which in Refusal::ALL {
        let timeouts = Timeouts {
            linger: Duration::from_secs(60),
            linger_bytes: 32 * 1024,
            ..Timeouts::default()
        };
        let (_r, mut o) = refused(which, timeouts).await;
        let (took, sent) = dropped_after(
            &mut o,
            &[0u8; 16 * 1024],
            Duration::ZERO,
            Duration::from_secs(20),
        )
        .await;
        assert!(
            took < Duration::from_secs(20),
            "{which:?}: dropped after {took:?}, not at the byte bound"
        );
        assert!(sent >= 32 * 1024, "{which:?}: dropped after {sent} bytes");
    }
}

// @spec DASH-AV-MDL-038, DSRV-HTTP-008
#[tokio::test]
async fn an_upload_refused_with_413_is_dropped_before_the_5_s_bound_when_a_client_sends_just_over_1_mib()
 {
    let (_r, mut o) = refused(Refusal::TooBig, Timeouts::default()).await;
    // 1 MiB and 64 KiB, once, then silence: the bytes are what ends the discard, not the 5 s.
    let (took, sent) = dropped_after(
        &mut o,
        &vec![0u8; 64 * 1024],
        Duration::from_millis(5),
        Duration::from_secs(20),
    )
    .await;
    assert!(
        took < Duration::from_millis(4500),
        "dropped after {took:?}, at the 5 s time bound and not at the 1 MiB bound"
    );
    assert!(sent >= 1024 * 1024, "dropped after {sent} bytes");
}

// @spec DASH-AV-MDL-020, DSRV-RTE-099
#[tokio::test]
async fn other_models_that_alone_pass_the_total_refuse_even_a_body_with_no_content_length_before_it_is_read()
 {
    let big = model("big", 2000);
    let limits = ModelLimits {
        max_total_bytes: 100,
        ..ModelLimits::default()
    };
    let r = rig_limits(&[("Big.vrm", big)], limits).await;
    let auth = bearer();
    let mut o = open(&r, "?name=New.vrm", &[("Authorization", &auth)], None).await;
    let x = o.answer().await; // no body byte was sent
    assert_eq!(x.status, 409);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"the stored models would total more than 100 bytes; delete one first"}"#
    );
}

// @spec DASH-AV-MDL-020, DSRV-RTE-104
#[tokio::test]
async fn the_count_is_checked_again_at_the_commit_for_a_file_stored_while_the_body_streamed() {
    let limits = ModelLimits {
        max_models: 2,
        ..ModelLimits::default()
    };
    let r = rig_limits(&[("One.vrm", model("one", 8))], limits).await;
    let (mut held, whole) = hold(&r, "Held").await; // 1 of 2 models: it passes the first check
    std::fs::write(r.models.join("Other.vrm"), model("other", 8)).unwrap();
    held.write(&whole[HEAD_BYTES..]).await.unwrap();
    let x = held.answer().await;
    assert_eq!(x.status, 409);
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"2 models are stored, the most the store holds; delete one first"}"#
    );
    assert_eq!(r.stored(), ["One.vrm", "Other.vrm"]);
    assert!(r.incoming().is_empty());
    std::fs::remove_file(r.models.join("Other.vrm")).unwrap();
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free after the 409"
    );
}

// @spec DSRV-RTE-105
#[tokio::test]
async fn a_commit_that_fails_with_an_operating_system_error_is_500_with_its_name_and_frees_the_slot()
 {
    if unsafe { libc::geteuid() } == 0 {
        return; // root ignores the permission bits
    }
    let r = rig(&[], "").await;
    let (mut held, whole) = hold(&r, "Fail").await;
    // The folder stops taking new names while the body streams: the link of the commit is refused.
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o555)).unwrap();
    held.write(&whole[HEAD_BYTES..]).await.unwrap();
    let x = held.answer().await;
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(x.status, 500);
    assert_eq!(x.text(), r#"{"ok":false,"detail":"EACCES"}"#);
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    assert!(r.stored().is_empty());
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free"
    );
}

// ------------------------------------------------------------------------------------------------- the checks before the file

// @spec DSRV-RTE-106, DSRV-RTE-082
#[tokio::test]
async fn a_head_judgement_that_throws_is_400_naming_the_entry_as_object_prototype_to_string_does_and_the_listing_keeps_its_error()
 {
    let r = rig(&[], "").await;
    let cases = [
        (
            r#","extensionsRequired":[{"toString":1}]"#,
            "[object Object]",
        ),
        (
            r#","extensionsRequired":["VRM",[{"toString":1}]]"#,
            "[object Array]",
        ),
        (
            r#","extensionsRequired":[[[{"toString":"x"}],2]]"#,
            "[object Array]",
        ),
    ];
    for (extra, tag) in cases {
        let x = up(&r, "?name=Odd.vrm", &glb_of(extra).bytes()).await;
        assert_eq!(x.status, 400, "{extra}: {}", x.text());
        assert_eq!(
            x.text(),
            format!(
                r#"{{"ok":false,"detail":"extensionsRequired names {tag}, which the renderer does not load"}}"#
            ),
            "{extra}"
        );
        assert_eq!(x.header("connection").as_deref(), Some("close"));
        assert!(r.ls().is_empty(), "{extra}: nothing left behind");
    }
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free"
    );
    // A file of that kind already in the folder is listed as a file that cannot be read.
    seed_file(
        &r.models,
        "Odd.vrm",
        &glb_of(r#","extensionsRequired":[{"toString":1}]"#).bytes(),
    );
    let listing = json(&get(r.port, "/avatar/models").await);
    let odd = listing["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "Odd.vrm")
        .unwrap()
        .clone();
    assert_eq!(odd["error"], "the file cannot be read (unknown error)");
}

/// A server whose model folder exists and cannot be written, or `None` (after saying why) when the effective user is root.
async fn unwritable(limits: ModelLimits) -> Option<Rig> {
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: the effective uid is 0, which ignores the permission bits");
        return None;
    }
    let r = rig_limits(&[("One.vrm", model("one", 8))], limits).await;
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o555)).unwrap();
    Some(r)
}

// @spec DSRV-RTE-101
#[tokio::test]
async fn a_first_chunk_with_a_bad_head_or_over_the_limit_is_answered_before_any_temporary_file_is_made()
 {
    let limits = ModelLimits {
        max_bytes: 4096,
        ..ModelLimits::default()
    };
    let Some(r) = unwritable(limits).await else {
        return;
    };
    let auth = bearer();
    let mut bad = glb_of("");
    bad.magic = b"gltf";
    let mut big_head = glb_of("");
    big_head.declared_total = Some(100_000);
    let cases: Vec<(&str, Vec<u8>, u16)> = vec![
        ("a bad head", bad.bytes(), 400),
        ("a total over the limit", big_head.bytes(), 413),
        ("a chunk over the limit", vec![0u8; 5000], 413),
    ];
    let mut got = Vec::new();
    for (why, body, _) in &cases {
        let mut o = open(&r, "?name=New.vrm", &[("Authorization", &auth)], None).await;
        o.write(body).await.unwrap(); // one chunk, and no end of the body
        got.push((why, o.answer().await));
    }
    let listed = r.ls();
    std::fs::set_permissions(&r.models, std::fs::Permissions::from_mode(0o755)).unwrap();
    for ((why, x), (_, _, status)) in got.iter().zip(&cases) {
        assert_eq!(x.status, *status, "{why}: {}", x.text());
    }
    assert_eq!(listed, ["One.vrm"], "no temporary file was made");
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free"
    );
}

// ------------------------------------------------------------------------------------------------------------ the commit's link

// @spec DSRV-RTE-104
#[tokio::test]
async fn a_name_taken_between_the_last_listing_and_the_link_is_409_stored_meanwhile_with_the_file_left_alone()
 {
    let make: Box<dyn FnOnce(PathBuf) -> ModelStore> = Box::new(|folder| {
        let once = AtomicBool::new(true);
        ModelStore::new(folder.clone()).with_link_hook(Arc::new(move || {
            if once.swap(false, Ordering::SeqCst) {
                std::fs::write(folder.join("Race.vrm"), "taken by hand").unwrap();
            }
        }))
    });
    let r = rig_with(
        &[],
        "",
        ModelLimits::default(),
        Some(make),
        Timeouts::default(),
    )
    .await;
    let x = up(&r, "?name=Race.vrm", &model("race", 8)).await;
    assert_eq!(x.status, 409, "{}", x.text());
    assert_eq!(
        x.text(),
        r#"{"ok":false,"detail":"a model of that name was stored meanwhile","name":"Race.vrm"}"#
    );
    assert_eq!(x.header("connection").as_deref(), Some("close"));
    assert_eq!(r.read("Race.vrm"), b"taken by hand");
    assert_eq!(r.ls(), ["Race.vrm"], "the temporary file is removed");
    assert_eq!(
        up(&r, "?name=Next.vrm", &model("n", 8)).await.status,
        201,
        "the slot is free after the 409"
    );
}

// ------------------------------------------------------------------------------------------------------------- the idle timer

// @spec DSRV-RTE-107
#[tokio::test]
async fn the_idle_limit_times_the_wait_for_the_next_frame_so_a_write_that_stalls_past_it_is_not_a_408()
 {
    let (entered_tx, entered) = mpsc::channel::<()>();
    let (release, gate) = mpsc::channel::<()>();
    let (entered_tx, gate) = (Mutex::new(entered_tx), Mutex::new(gate));
    let first = AtomicBool::new(true);
    let make: Box<dyn FnOnce(PathBuf) -> ModelStore> = Box::new(move |folder| {
        ModelStore::new(folder).with_write_fault(Arc::new(move || {
            if first.swap(false, Ordering::SeqCst) {
                entered_tx.lock().unwrap().send(()).unwrap();
                // The first write is held until the test lets it go; a hold nobody ends fails the test instead of hanging it.
                gate.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(60))
                    .unwrap();
            }
            None
        }))
    });
    let idle = Duration::from_millis(200);
    let limits = ModelLimits {
        idle,
        ..ModelLimits::default()
    };
    let r = rig_with(&[], "", limits, Some(make), Timeouts::default()).await;
    let whole = model("stall", 64);
    let mut o = open_authorised(&r, "?name=Stall.vrm", &whole, whole.len()).await;
    tokio::task::spawn_blocking(move || entered.recv_timeout(Duration::from_secs(60)).unwrap())
        .await
        .unwrap();
    // The write is pending; no body frame is awaited, so the idle limit has nothing to time however long the write takes.
    tokio::time::sleep(idle * 4).await;
    release.send(()).unwrap();
    let x = o.answer().await;
    assert_eq!(x.status, 201, "{}", x.text());
    assert_eq!(r.read("Stall.vrm"), whole);
}

// ------------------------------------------------------------------------------------------------------------- the error names

// @spec DSRV-RTE-105
#[test]
fn an_operating_system_error_is_named_as_libuv_names_it() {
    let path = Path::new("/models");
    for (errno, line) in [
        (libc::EFBIG, "EFBIG: file too large, write"),
        (libc::EMLINK, "EMLINK: too many links, write"),
        (libc::ENOTEMPTY, "ENOTEMPTY: directory not empty, write"),
        (libc::EXDEV, "EXDEV: cross-device link not permitted, write"),
        (libc::ENOSPC, "ENOSPC: no space left on device, write"),
        (libc::EACCES, "EACCES: permission denied, write"),
    ] {
        assert_eq!(
            routes::Fail::io(&io::Error::from_raw_os_error(errno), "write", path),
            routes::Fail::Error(format!("Error: {line} '/models'")),
            "{errno}"
        );
    }
}

// @spec DSRV-RTE-105
#[tokio::test]
async fn a_write_that_fails_with_a_named_error_other_than_a_full_disk_is_500_with_its_name() {
    let make: Box<dyn FnOnce(PathBuf) -> ModelStore> = Box::new(|folder| {
        ModelStore::new(folder)
            .with_write_fault(Arc::new(|| Some(io::Error::from_raw_os_error(libc::EFBIG))))
    });
    let r = rig_with(
        &[],
        "",
        ModelLimits::default(),
        Some(make),
        Timeouts::default(),
    )
    .await;
    let x = up(&r, "?name=Big.vrm", &model("b", 8)).await;
    assert_eq!(x.status, 500);
    assert_eq!(x.text(), r#"{"ok":false,"detail":"EFBIG"}"#);
    assert!(r.ls().is_empty());
}
