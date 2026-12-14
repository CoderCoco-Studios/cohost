//! The UI bundle: `GET /`, `GET`/`HEAD` for `/assets/*` and `/favicon.svg`. Ported from `services/dashboard/test/static.test.ts`
//! (DASH-SRV-HTTP-001, DASH-SRV-BUILD-001, -003, -004, -005).
mod common;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::locations::Layout;
use cohost_dashboard::routes;
use common::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const INDEX: &str = r#"<!doctype html><title>__COHOST_NAME__ dashboard</title><meta name="cohost-name" content="__COHOST_NAME__"><script type="module" src="/assets/index-abc.js"></script>"#;

struct Site {
    dir: tempfile::TempDir,
    ui: PathBuf,
    listeners: Listeners,
    port: u16,
}

async fn serve_named(ui: &Path, name: &str, keep: tempfile::TempDir) -> Site {
    serve_in(ui, name, keep, false).await
}

async fn serve_in(ui: &Path, name: &str, keep: tempfile::TempDir, installed: bool) -> Site {
    let mut app = build_app(
        open_store(keep.path(), None),
        ui.to_path_buf(),
        keep.path().join("no-docs"),
    );
    app.cohost_name = name.to_string();
    app.installed = installed;
    let app = Arc::new(app);
    let listeners = start_listeners(ListenerOptions {
        router: routes::router(app),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap();
    let port = listeners.full_addr.port();
    Site {
        ui: ui.to_path_buf(),
        dir: keep,
        listeners,
        port,
    }
}

/// A fake `dist-ui` with an index, two hashed assets and a favicon, plus a file outside it that a traversal must never reach.
async fn built(name: &str) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let ui = dir.path().join("dist-ui");
    std::fs::create_dir_all(ui.join("assets")).unwrap();
    std::fs::write(ui.join("index.html"), INDEX).unwrap();
    std::fs::write(ui.join("assets/index-abc.js"), "console.log(1)").unwrap();
    std::fs::write(ui.join("assets/index-abc.css"), "body{}").unwrap();
    std::fs::write(ui.join("favicon.svg"), "<svg/>").unwrap();
    std::fs::write(dir.path().join("secret.txt"), "TOP SECRET").unwrap();
    std::os::unix::fs::symlink(dir.path().join("secret.txt"), ui.join("assets/leak.txt")).unwrap();
    serve_named(&ui, name, dir).await
}

// @spec DASH-SRV-HTTP-001
#[tokio::test]
async fn get_slash_serves_the_built_index_with_the_cohost_name_html_escaped_uncached_and_read_per_request()
 {
    let s = built("Coco").await;
    let r = get(s.port, "/").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-cache"));
    let body = r.text();
    assert!(body.contains("<title>Coco dashboard</title>"), "{body}");
    assert!(body.contains(r#"<meta name="cohost-name" content="Coco">"#));
    assert!(!body.contains("__COHOST_NAME__"));
    assert_eq!(
        r.header("content-length").as_deref(),
        Some(&*body.len().to_string())
    );
    // Read per request: a rebuilt index is visible without a restart.
    std::fs::write(s.ui.join("index.html"), "<p>__COHOST_NAME__ v2</p>").unwrap();
    assert_eq!(get(s.port, "/").await.text(), "<p>Coco v2</p>");
    // The LAN listener serves the page too (without `sink` it redirects to the sink view first).
    let lan = get(s.listeners.lan_addr.port(), "/?sink=1").await;
    assert_eq!((lan.status, lan.text().as_str()), (200, "<p>Coco v2</p>"));
}

// @spec DASH-SRV-HTTP-001
#[tokio::test]
async fn the_cohost_name_is_escaped_as_html_and_a_dollar_stays_literal() {
    let dir = tempfile::tempdir().unwrap();
    let ui = dir.path().join("dist-ui");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(ui.join("index.html"), INDEX).unwrap();
    let s = serve_named(&ui, r#"A&B <i>"x"</i> 'y' $& $1"#, dir).await;
    let body = get(s.port, "/").await.text();
    assert!(
        body.contains(
            r#"content="A&amp;B &lt;i&gt;&quot;x&quot;&lt;/i&gt; &#39;y&#39; $&amp; $1""#
        ),
        "{body}"
    );
    assert!(!body.contains("<i>"));
}

// @spec DASH-SRV-BUILD-003
#[tokio::test]
async fn get_and_head_for_an_asset_answer_the_file_with_type_length_nosniff_etag_and_the_immutable_cache_the_favicon_is_no_cache()
 {
    let s = built("Coco").await;
    for method in ["GET", "HEAD"] {
        let r = raw(s.port, method, "/assets/index-abc.js", &[], b"").await;
        assert_eq!(r.status, 200, "{method}");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("text/javascript; charset=utf-8")
        );
        assert_eq!(
            r.header("content-length").as_deref(),
            Some("14"),
            "{method}"
        );
        assert_eq!(
            r.header("x-content-type-options").as_deref(),
            Some("nosniff")
        );
        assert_eq!(
            r.header("cache-control").as_deref(),
            Some("public, max-age=31536000, immutable")
        );
        let etag = r.header("etag").unwrap();
        assert!(
            etag.starts_with("W/\"e-")
                && etag.ends_with('"')
                && etag[5..etag.len() - 1]
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit()),
            "{etag}"
        );
        assert_eq!(
            r.text(),
            if method == "GET" {
                "console.log(1)"
            } else {
                ""
            }
        );
    }
    let css = get(s.port, "/assets/index-abc.css").await;
    assert_eq!(
        css.header("content-type").as_deref(),
        Some("text/css; charset=utf-8")
    );
    let fav = get(s.port, "/favicon.svg").await;
    assert_eq!(fav.header("content-type").as_deref(), Some("image/svg+xml"));
    assert_eq!(fav.header("cache-control").as_deref(), Some("no-cache"));
    // Both listeners serve the UI's files.
    let lan = get(s.listeners.lan_addr.port(), "/assets/index-abc.js").await;
    assert_eq!((lan.status, lan.text().as_str()), (200, "console.log(1)"));
}

// @spec DASH-SRV-BUILD-003
#[tokio::test]
async fn a_matching_if_none_match_answers_304_with_only_etag_and_cache_control() {
    let s = built("Coco").await;
    let first = get(s.port, "/assets/index-abc.js").await;
    let etag = first.header("etag").unwrap();
    let r = raw(
        s.port,
        "GET",
        "/assets/index-abc.js",
        &[("if-none-match", &etag)],
        b"",
    )
    .await;
    assert_eq!(r.status, 304);
    assert_eq!(r.header("etag"), Some(etag));
    assert_eq!(
        r.header("cache-control").as_deref(),
        Some("public, max-age=31536000, immutable")
    );
    assert!(r.body.is_empty());
    let mut names: Vec<String> = r
        .names()
        .into_iter()
        .filter(|n| !["date", "connection", "keep-alive"].contains(&n.as_str()))
        .collect();
    names.sort();
    assert_eq!(names, ["cache-control", "etag"]);
    let star = raw(
        s.port,
        "GET",
        "/assets/index-abc.js",
        &[("if-none-match", "*")],
        b"",
    )
    .await;
    assert_eq!(star.status, 304);
}

// @spec DASH-SRV-BUILD-004
#[tokio::test]
async fn a_missing_file_a_directory_and_a_symlink_out_of_dist_ui_are_a_plain_text_404_that_reads_nothing_outside()
 {
    let s = built("Coco").await;
    for p in [
        "/assets/nope.js",
        "/assets/",
        "/assets",
        "/assets/leak.txt",
        "/assets/%2e%2e/%2e%2e/secret.txt",
        "/assets/..%2f..%2fsecret.txt",
        "/favicon.svg/x",
    ] {
        let r = get(s.port, p).await;
        assert_eq!(r.status, 404, "{p}");
        assert!(!r.text().contains("TOP SECRET"), "{p}");
    }
    let r = get(s.port, "/assets/nope.js").await;
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(r.text(), "not found");
    assert_eq!(r.header("content-length").as_deref(), Some("9"));
}

// @spec DASH-SRV-BUILD-004
#[tokio::test]
async fn a_malformed_escape_or_a_nul_in_an_asset_path_is_a_400() {
    let s = built("Coco").await;
    for p in [
        "/assets/%E0%A4%A",
        "/assets/a%00b.js",
        "/assets/%ff",
        "/assets/%",
    ] {
        let r = get(s.port, p).await;
        assert_eq!(r.status, 400, "{p}");
        assert_eq!(r.text(), "bad request");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("text/plain; charset=utf-8")
        );
    }
}

// @spec DASH-SRV-BUILD-003
#[tokio::test]
async fn only_get_and_head_are_served_here_any_other_method_is_the_unknown_route_404() {
    let s = built("Coco").await;
    for (m, p) in [
        ("POST", "/assets/index-abc.js"),
        ("DELETE", "/assets/index-abc.js"),
        ("GET", "/no-such-route"),
        ("POST", "/"),
        ("HEAD", "/"),
        ("PUT", "/favicon.svg"),
    ] {
        let r = raw(s.port, m, p, &[], b"").await;
        assert_eq!(r.status, 404, "{m} {p}");
        if m != "HEAD" {
            assert_eq!(r.text(), "not found", "{m} {p}");
        }
    }
}

// @spec DASH-SRV-BUILD-005
#[tokio::test]
async fn with_no_built_index_get_slash_is_a_503_dashboard_not_built_page_naming_mise_run_build_and_loading_nothing()
 {
    let dir = tempfile::tempdir().unwrap();
    let s = serve_named(&dir.path().join("nowhere"), "Coco", dir).await;
    let r = get(s.port, "/").await;
    assert_eq!(r.status, 503);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let body = r.text();
    assert!(body.contains("<title>Dashboard not built</title>"));
    assert!(body.contains("mise run build"));
    for banned in ["<script", "<link", "src=", "href=", "@import", "url("] {
        assert!(
            !body.to_lowercase().contains(banned),
            "loads something: {banned}"
        );
    }
    assert_eq!(
        r.header("content-length").as_deref(),
        Some(&*body.len().to_string())
    );
    assert_eq!(get(s.port, "/assets/index-abc.js").await.status, 404);
    let other = get(s.port, "/no-such-route").await;
    assert_eq!(
        (other.status, other.text().as_str()),
        (404, "not found"),
        "every other route is unaffected"
    );
    // A directory named index.html is not a built page.
    std::fs::create_dir_all(s.dir.path().join("nowhere/index.html")).unwrap();
    assert_eq!(get(s.port, "/").await.status, 503);
}

// @spec DASH-SRV-BUILD-003
#[test]
fn the_ui_directory_is_the_layouts_dist_ui_in_a_checkout_and_ui_in_an_install() {
    let checkout = Layout::Checkout {
        root: PathBuf::from("/src/cohost"),
    };
    assert_eq!(
        checkout.ui_dir(),
        PathBuf::from("/src/cohost/services/dashboard/dist-ui")
    );
    let installed = Layout::Installed {
        resources: PathBuf::from("/opt/cohost/usr/lib/cohost"),
        bin_dir: PathBuf::from("/opt/cohost/usr/bin"),
    };
    assert_eq!(
        installed.ui_dir(),
        PathBuf::from("/opt/cohost/usr/lib/cohost/ui")
    );
}

// @spec DASH-SRV-BUILD-005
#[tokio::test]
async fn in_an_installed_app_the_not_built_page_says_to_install_again_and_names_no_build_command() {
    let dir = tempfile::tempdir().unwrap();
    let s = serve_in(&dir.path().join("nowhere"), "Coco", dir, true).await;
    let r = get(s.port, "/").await;
    assert_eq!(r.status, 503);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let body = r.text();
    assert!(body.contains("<title>Dashboard not built</title>"));
    assert!(body.contains("Install the release again"), "{body}");
    assert!(!body.contains("mise"), "{body}");
    for banned in ["<script", "<link", "src=", "href=", "@import", "url("] {
        assert!(
            !body.to_lowercase().contains(banned),
            "loads something: {banned}"
        );
    }
}

// @spec DASH-SRV-HTTP-004
#[tokio::test]
async fn a_file_that_cannot_be_read_is_a_500_whose_body_is_the_error_text_node_prints() {
    use std::os::unix::fs::PermissionsExt;
    let s = built("Coco").await;
    let asset = s.ui.join("assets/index-abc.js");
    std::fs::set_permissions(&asset, std::fs::Permissions::from_mode(0o000)).unwrap();
    // A superuser reads any file, so the test only holds for another user.
    if std::fs::read(&asset).is_ok() {
        return;
    }
    let r = get(s.port, "/assets/index-abc.js").await;
    assert_eq!(r.status, 500);
    assert_eq!(
        r.text(),
        format!(
            "Error: EACCES: permission denied, open '{}'",
            asset.display()
        )
    );
}

/// The policy `GET /` must carry for `host`, with `hashes` the `'sha256-…'` sources of the page's inline scripts.
fn page_policy(hashes: &str, host: &str) -> String {
    format!(
        "default-src 'none'; script-src 'self'{hashes}; style-src 'self'; frame-src 'self'; connect-src 'self' ws://{host}; img-src 'self' data: blob:; media-src 'self' data: blob:"
    )
}

fn sha256_source(script: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    let digest = sha2::Sha256::digest(script.as_bytes());
    format!(
        " 'sha256-{}'",
        base64::engine::general_purpose::STANDARD.encode(digest)
    )
}

// @spec DASH-SRV-HTTP-025
#[tokio::test]
async fn get_slash_carries_the_page_policy_allowing_each_inline_script_by_its_hash_and_websockets_to_the_requested_host()
 {
    let dir = tempfile::tempdir().unwrap();
    let ui = dir.path().join("dist-ui");
    std::fs::create_dir_all(&ui).unwrap();
    let theme =
        "\n      try { document.documentElement.dataset.theme = \"dark\"; } catch (e) {}\n    ";
    let other = "window.x = 1;";
    std::fs::write(
        ui.join("index.html"),
        format!(
            r#"<!doctype html><title>__COHOST_NAME__</title><script>{theme}</script><script type="module" crossorigin src="/assets/index-abc.js"></script><SCRIPT data-x="1">{other}</SCRIPT>"#
        ),
    )
    .unwrap();
    let s = serve_named(&ui, "Coco", dir).await;

    let r = get(s.port, "/").await;
    assert_eq!(r.status, 200);
    let hashes = format!("{}{}", sha256_source(theme), sha256_source(other));
    assert_eq!(
        r.header("content-security-policy"),
        Some(page_policy(&hashes, &format!("127.0.0.1:{}", s.port)))
    );

    // The WebSocket source follows the Host the page was asked for, so the LAN listener's page reaches its own socket.
    let lan_port = s.listeners.lan_addr.port();
    let lan = get(lan_port, "/?sink=1").await;
    assert_eq!(
        lan.header("content-security-policy"),
        Some(page_policy(&hashes, &format!("127.0.0.1:{lan_port}")))
    );

    // A page with no inline script names no hash.
    std::fs::write(s.ui.join("index.html"), INDEX).unwrap();
    assert_eq!(
        get(s.port, "/").await.header("content-security-policy"),
        Some(page_policy("", &format!("127.0.0.1:{}", s.port)))
    );
}

// @spec DASH-SRV-HTTP-025
#[tokio::test]
async fn the_page_policy_names_no_websocket_host_that_is_not_a_plain_host_and_port() {
    let s = built("Coco").await;
    let r = raw(
        s.port,
        "GET",
        "/",
        &[("Host", "localhost:1; script-src *")],
        b"",
    )
    .await;
    if r.status == 200 {
        let p = r.header("content-security-policy").unwrap();
        assert!(!p.contains("script-src *"), "{p}");
        assert!(p.contains("connect-src 'self';"), "{p}");
    }
}
