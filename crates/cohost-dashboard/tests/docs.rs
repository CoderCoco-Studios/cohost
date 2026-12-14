//! The docs site under `/cohost`. Ported from `services/dashboard/test/docs.test.ts` (DASH-SRV-DOCS-001 to -011).
mod common;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::locations::Layout;
use cohost_dashboard::routes;
use common::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct Fixture {
    _tmp: tempfile::TempDir,
    tmp: PathBuf,
    dist: PathBuf,
    port: u16,
    listeners: Listeners,
}

fn put(root: &Path, rel: &str, body: &str) -> PathBuf {
    let f = root.join(rel);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, body).unwrap();
    f
}

async fn serve_dir(tmp: &Path, docs: &Path) -> Listeners {
    let app = app_over(
        open_store(&tmp.join("store"), None),
        tmp.join("ui"),
        docs.to_path_buf(),
    );
    start_listeners(ListenerOptions {
        router: routes::router(app),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap()
}

/// A built site, plus things outside it that a request must never reach.
async fn fixture() -> Fixture {
    let t = tempfile::tempdir().unwrap();
    let tmp = t.path().canonicalize().unwrap();
    let dist = tmp.join("dist");
    put(&dist, "index.html", "<h1>home</h1>");
    put(&dist, "404.html", "<h1>custom 404</h1>");
    put(&dist, "guide/operate/health.html", "<h1>health</h1>");
    put(&dist, "guide/operate/index.html", "<h1>operate index</h1>");
    put(
        &dist,
        "advanced/testing/index.html",
        "<h1>testing index</h1>",
    );
    put(&dist, "advanced/only-dir/readme.txt", "no index here");
    put(&dist, "assets/app.abc123.js", "export const a = 1;");
    put(&dist, "assets/deep/er/style.css", "body{}");
    put(&dist, "favicon.svg", "<svg/>");
    put(&dist, "LOGO.PNG", "png");
    put(&dist, "noext", "raw");
    put(&dist, "data.json", "{}");
    put(&dist, "page.html", "<h1>explicit html</h1>");
    put(&dist, "both.html", "<h1>both.html</h1>");
    put(&dist, "both", "plain file named both");
    put(&dist, "weird name.html", "<h1>spaces</h1>");
    put(&tmp, "secret.txt", "outside secret");
    put(&tmp, "outdir/index.html", "<h1>outside dir</h1>");
    put(&tmp, "outdir/x.txt", "outside x");
    put(&tmp, "package.json", "{\"name\":\"outer\"}");
    let sym = std::os::unix::fs::symlink;
    sym(tmp.join("secret.txt"), dist.join("link-out.txt")).unwrap();
    sym(tmp.join("secret.txt"), dist.join("link-out2.html")).unwrap();
    sym(tmp.join("outdir"), dist.join("linkdir")).unwrap();
    sym(dist.join("page.html"), dist.join("link-in.html")).unwrap();
    std::fs::create_dir_all(dist.join("idxlink")).unwrap();
    sym(
        tmp.join("outdir/index.html"),
        dist.join("idxlink/index.html"),
    )
    .unwrap();
    let listeners = serve_dir(&tmp, &dist).await;
    let port = listeners.full_addr.port();
    Fixture {
        _tmp: t,
        tmp,
        dist,
        port,
        listeners,
    }
}

async fn doc(f: &Fixture, path: &str) -> Resp {
    get(f.port, path).await
}

// @spec DASH-SRV-DOCS-001
#[test]
fn the_docs_directory_is_the_layouts_and_never_one_found_from_the_working_directory() {
    let checkout = Layout::Checkout {
        root: PathBuf::from("/src/cohost"),
    };
    assert_eq!(
        checkout.docs_dir(),
        PathBuf::from("/src/cohost/docs/.vitepress/dist")
    );
    let installed = Layout::Installed {
        resources: PathBuf::from("/opt/cohost/usr/lib/cohost"),
        bin_dir: PathBuf::from("/opt/cohost/usr/bin"),
    };
    assert_eq!(
        installed.docs_dir(),
        PathBuf::from("/opt/cohost/usr/lib/cohost/docs")
    );
    // The working directory plays no part: no function of the files module finds a docs directory.
    let files =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/files.rs")).unwrap();
    assert!(
        !files.contains("current_dir"),
        "files.rs reads the working directory"
    );
}

// @spec DASH-SRV-DOCS-001
#[tokio::test]
async fn serving_never_writes_to_the_docs_directory() {
    let f = fixture().await;
    let snap = |dir: &Path| {
        let mut all = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let e = e.unwrap();
                let m = std::fs::symlink_metadata(e.path()).unwrap();
                if m.is_dir() {
                    stack.push(e.path());
                }
                all.push((e.path(), m.modified().unwrap()));
            }
        }
        all.sort();
        all
    };
    let before = snap(&f.dist);
    for p in [
        "/cohost/",
        "/cohost/guide/operate/health",
        "/cohost/nope",
        "/cohost/assets/app.abc123.js",
    ] {
        doc(&f, p).await;
    }
    assert_eq!(snap(&f.dist), before);
}

// @spec DASH-SRV-DOCS-001
#[tokio::test]
async fn only_cohost_and_cohost_slash_paths_are_docs_paths() {
    let f = fixture().await;
    for p in ["/cohostx", "/cohost.html", "/cohost-x/"] {
        let r = doc(&f, p).await;
        assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{p}");
    }
}

// @spec DASH-SRV-DOCS-002
#[tokio::test]
async fn a_path_with_an_empty_remainder_or_a_trailing_slash_serves_only_the_remainder_index_html() {
    let f = fixture().await;
    let a = doc(&f, "/cohost/").await;
    assert_eq!((a.status, a.text().as_str()), (200, "<h1>home</h1>"));
    assert_eq!(
        doc(&f, "/cohost/guide/operate/").await.text(),
        "<h1>operate index</h1>"
    );
    assert_eq!(doc(&f, "/cohost/advanced/only-dir/").await.status, 404);
    assert_eq!(doc(&f, "/cohost/assets/").await.status, 404);
    assert_eq!(
        doc(&f, "/cohost/page.html/").await.status,
        404,
        "never page.html itself"
    );
}

// @spec DASH-SRV-DOCS-002
#[tokio::test]
async fn a_remainder_is_served_as_the_file_it_names_else_with_html_appended_a_regular_file_wins() {
    let f = fixture().await;
    assert_eq!(doc(&f, "/cohost/favicon.svg").await.text(), "<svg/>");
    assert_eq!(
        doc(&f, "/cohost/page.html").await.text(),
        "<h1>explicit html</h1>"
    );
    assert_eq!(
        doc(&f, "/cohost/guide/operate/health").await.text(),
        "<h1>health</h1>"
    );
    assert_eq!(
        doc(&f, "/cohost/both").await.text(),
        "plain file named both"
    );
    assert_eq!(
        doc(&f, "/cohost/weird%20name").await.text(),
        "<h1>spaces</h1>"
    );
    assert_eq!(
        doc(&f, "/cohost/link-in.html").await.text(),
        "<h1>explicit html</h1>",
        "a symlink that stays inside is a regular file"
    );
    assert_eq!(
        doc(&f, "/cohost/guide/operate/health?x=1#y").await.status,
        200
    );
}

// @spec DASH-SRV-DOCS-003
#[tokio::test]
async fn a_directory_with_an_index_asked_for_without_the_slash_is_a_301_to_the_slash_form_with_the_query_kept()
 {
    let f = fixture().await;
    let a = doc(&f, "/cohost").await;
    assert_eq!(a.status, 301);
    assert_eq!(a.header("location").as_deref(), Some("/cohost/"));
    let b = doc(&f, "/cohost/advanced/testing?tab=2&x=%20y").await;
    assert_eq!(b.status, 301);
    assert_eq!(
        b.header("location").as_deref(),
        Some("/cohost/advanced/testing/?tab=2&x=%20y")
    );
    assert!(b.body.is_empty());
    assert_eq!(b.header("content-length").as_deref(), Some("0"));
    assert_eq!(
        doc(&f, "/cohost?a=1").await.header("location").as_deref(),
        Some("/cohost/?a=1")
    );
    assert_eq!(
        doc(&f, "/cohost/guide/operate")
            .await
            .header("location")
            .as_deref(),
        Some("/cohost/guide/operate/")
    );
}

// @spec DASH-SRV-DOCS-003
#[tokio::test]
async fn a_file_wins_over_a_same_named_directory_and_a_directory_without_an_index_is_not_redirected()
 {
    let f = fixture().await;
    put(&f.dist, "clash.html", "<h1>clash file</h1>");
    put(&f.dist, "clash/index.html", "<h1>clash dir</h1>");
    assert_eq!(doc(&f, "/cohost/clash").await.status, 200);
    assert_eq!(doc(&f, "/cohost/clash").await.text(), "<h1>clash file</h1>");
    assert_eq!(doc(&f, "/cohost/advanced/only-dir").await.status, 404);
}

// @spec DASH-SRV-DOCS-004
#[tokio::test]
async fn an_unknown_path_is_a_404_with_the_built_404_html_and_its_headers() {
    let f = fixture().await;
    let r = doc(&f, "/cohost/no/such/page").await;
    assert_eq!(r.status, 404);
    assert_eq!(r.text(), "<h1>custom 404</h1>");
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(r.header("content-length").as_deref(), Some("19"));
    assert_eq!(
        r.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-cache"));
}

// @spec DASH-SRV-DOCS-004
#[tokio::test]
async fn without_a_404_html_the_404_is_the_plain_text_not_found() {
    let t = tempfile::tempdir().unwrap();
    let bare = t.path().join("bare");
    put(&bare, "index.html", "<h1>bare</h1>");
    let l = serve_dir(t.path(), &bare).await;
    let r = get(l.full_addr.port(), "/cohost/nope").await;
    assert_eq!((r.status, r.text().as_str()), (404, "not found"));
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(r.header("content-length").as_deref(), Some("9"));
}

// @spec DASH-SRV-DOCS-005
#[tokio::test]
async fn content_type_comes_from_the_extension_case_insensitively_with_content_length_and_nosniff()
{
    let f = fixture().await;
    for n in [
        "a.mjs", "b.woff2", "c.jpg", "d.JPEG", "e.webp", "f.ico", "g.txt", "h.CSS", "i.JS",
    ] {
        put(&f.dist, n, "x");
    }
    for (file, kind) in [
        ("page.html", "text/html; charset=utf-8"),
        ("assets/app.abc123.js", "text/javascript; charset=utf-8"),
        ("a.mjs", "text/javascript; charset=utf-8"),
        ("i.JS", "text/javascript; charset=utf-8"),
        ("assets/deep/er/style.css", "text/css; charset=utf-8"),
        ("h.CSS", "text/css; charset=utf-8"),
        ("data.json", "application/json"),
        ("favicon.svg", "image/svg+xml"),
        ("b.woff2", "font/woff2"),
        ("LOGO.PNG", "image/png"),
        ("c.jpg", "image/jpeg"),
        ("d.JPEG", "image/jpeg"),
        ("e.webp", "image/webp"),
        ("f.ico", "image/x-icon"),
        ("g.txt", "text/plain; charset=utf-8"),
        ("noext", "application/octet-stream"),
    ] {
        let r = doc(&f, &format!("/cohost/{file}")).await;
        assert_eq!(r.status, 200, "{file}");
        assert_eq!(r.header("content-type").as_deref(), Some(kind), "{file}");
        assert_eq!(
            r.header("x-content-type-options").as_deref(),
            Some("nosniff"),
            "{file}"
        );
        assert_eq!(
            r.header("content-length"),
            Some(r.body.len().to_string()),
            "{file}"
        );
    }
}

// @spec DASH-SRV-DOCS-006
#[tokio::test]
async fn etag_is_size_and_mtime_in_hex_assets_get_an_immutable_year_everything_else_no_cache() {
    let f = fixture().await;
    let file = put(&f.dist, "etag.txt", &"x".repeat(300));
    let mtime = SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_000_500);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    let r = doc(&f, "/cohost/etag.txt").await;
    assert_eq!(
        r.header("etag"),
        Some(format!("W/\"{:x}-{:x}\"", 300, 1_700_000_000_500u64)),
        "size 300 is 12c and the mtime is in milliseconds"
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-cache"));
    let a = doc(&f, "/cohost/assets/deep/er/style.css").await;
    assert_eq!(
        a.header("cache-control").as_deref(),
        Some("public, max-age=31536000, immutable")
    );
    assert_eq!(
        doc(&f, "/cohost/").await.header("cache-control").as_deref(),
        Some("no-cache")
    );
    assert_eq!(
        doc(&f, "/cohost/guide/operate/health")
            .await
            .header("cache-control")
            .as_deref(),
        Some("no-cache")
    );
}

// @spec DASH-SRV-DOCS-006
#[tokio::test]
async fn if_none_match_listing_the_etag_with_or_without_w_or_star_is_a_304_with_only_etag_and_cache_control()
 {
    let f = fixture().await;
    let first = doc(&f, "/cohost/assets/app.abc123.js").await;
    let etag = first.header("etag").unwrap();
    let unweak = etag.trim_start_matches("W/").to_string();
    for inm in [
        etag.clone(),
        unweak.clone(),
        format!("\"zzz\", {etag}"),
        format!("W/\"other\",{unweak}"),
        "*".to_string(),
        format!("  {etag}  "),
    ] {
        let r = raw(
            f.port,
            "GET",
            "/cohost/assets/app.abc123.js",
            &[("if-none-match", &inm)],
            b"",
        )
        .await;
        assert_eq!(r.status, 304, "{inm}");
        let mut names: Vec<String> = r
            .names()
            .into_iter()
            .filter(|n| !["date", "connection", "keep-alive"].contains(&n.as_str()))
            .collect();
        names.sort();
        assert_eq!(names, ["cache-control", "etag"], "{inm}");
        assert_eq!(
            r.header("cache-control").as_deref(),
            Some("public, max-age=31536000, immutable")
        );
        assert!(r.body.is_empty());
    }
    let other = raw(
        f.port,
        "GET",
        "/cohost/assets/app.abc123.js",
        &[("if-none-match", "W/\"nope\"")],
        b"",
    )
    .await;
    assert_eq!(other.status, 200);
    let page_etag = doc(&f, "/cohost/page.html").await.header("etag").unwrap();
    let page = raw(
        f.port,
        "GET",
        "/cohost/page.html",
        &[("if-none-match", &page_etag)],
        b"",
    )
    .await;
    assert_eq!(page.status, 304);
    assert_eq!(page.header("cache-control").as_deref(), Some("no-cache"));
}

// @spec DASH-SRV-DOCS-007
#[tokio::test]
async fn a_malformed_escape_invalid_utf8_or_a_nul_in_the_remainder_is_a_400_and_reads_nothing() {
    let f = fixture().await;
    for p in [
        "/cohost/%00",
        "/cohost/a%00b",
        "/cohost/%E0%A4%A",
        "/cohost/%ff",
        "/cohost/%",
        "/cohost/page.html%00.png",
    ] {
        let r = doc(&f, p).await;
        assert_eq!(r.status, 400, "{p}");
        assert_eq!(r.text(), "bad request");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("text/plain; charset=utf-8")
        );
    }
}

// @spec DASH-SRV-DOCS-008
#[tokio::test]
async fn a_remainder_that_decodes_to_a_path_outside_the_docs_directory_is_the_404_answer() {
    let f = fixture().await;
    for p in [
        "/cohost/..%2f..%2fpackage.json",
        "/cohost/..%2fsecret.txt",
        "/cohost/%2e%2e%2fsecret.txt",
        "/cohost/guide%2f..%2f..%2fsecret.txt",
        "/cohost/%2fetc%2fpasswd",
        "/cohost/..%2foutdir%2f",
    ] {
        let r = doc(&f, p).await;
        assert_eq!(r.status, 404, "{p}");
        assert_eq!(r.text(), "<h1>custom 404</h1>", "{p}");
    }
}

// @spec DASH-SRV-DOCS-008
#[tokio::test]
async fn a_symlink_whose_target_is_outside_the_docs_directory_is_never_followed() {
    let f = fixture().await;
    for p in [
        "/cohost/link-out.txt",
        "/cohost/link-out2",
        "/cohost/link-out2.html",
        "/cohost/linkdir/x.txt",
        "/cohost/linkdir/",
        "/cohost/linkdir",
        "/cohost/idxlink/",
        "/cohost/idxlink",
    ] {
        let r = doc(&f, p).await;
        assert_eq!(r.status, 404, "{p}");
        assert_eq!(r.text(), "<h1>custom 404</h1>", "{p}");
    }
}

// @spec DASH-SRV-DOCS-009
#[tokio::test]
async fn while_index_html_is_not_a_regular_file_every_docs_request_is_a_503_page_naming_mise_run_docs_build()
 {
    let t = tempfile::tempdir().unwrap();
    let unbuilt = t.path().join("unbuilt");
    std::fs::create_dir_all(&unbuilt).unwrap();
    let l = serve_dir(t.path(), &unbuilt).await;
    let port = l.full_addr.port();
    for (p, m) in [
        ("/cohost/", "GET"),
        ("/cohost", "GET"),
        ("/cohost/anything", "GET"),
        ("/cohost/%00", "GET"),
        ("/cohost/..%2fx", "GET"),
        ("/cohost/", "HEAD"),
    ] {
        let r = raw(port, m, p, &[], b"").await;
        assert_eq!(r.status, 503, "{p}");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
        if m == "GET" {
            let b = r.text();
            assert!(b.contains("<title>Docs not built</title>"));
            assert!(b.contains("not been built"));
            assert!(b.contains("mise run docs:build"));
            assert!(b.contains("<code>mise run app</code> builds them when it starts"));
            for banned in [
                "<script", "<link", "<img", "src=", "href=", "@import", "url(",
            ] {
                assert!(
                    !b.to_lowercase().contains(banned),
                    "loads something: {banned}"
                );
            }
            assert_eq!(r.header("content-length"), Some(b.len().to_string()));
        }
    }
    std::fs::create_dir_all(unbuilt.join("index.html")).unwrap(); // a directory named index.html is not a built site
    assert_eq!(get(port, "/cohost/").await.status, 503);
}

// @spec DASH-SRV-DOCS-009
#[tokio::test]
async fn a_build_that_finishes_while_the_dashboard_runs_is_served_without_a_restart() {
    let t = tempfile::tempdir().unwrap();
    let late = t.path().join("late");
    std::fs::create_dir_all(&late).unwrap();
    let l = serve_dir(t.path(), &late).await;
    let port = l.full_addr.port();
    assert_eq!(get(port, "/cohost/").await.status, 503);
    put(&late, "index.html", "<h1>late</h1>");
    let r = get(port, "/cohost/").await;
    assert_eq!((r.status, r.text().as_str()), (200, "<h1>late</h1>"));
}

// @spec DASH-SRV-DOCS-010
#[tokio::test]
async fn head_answers_the_status_and_headers_get_would_with_no_body() {
    let f = fixture().await;
    for (p, inm) in [
        ("/cohost/", None),
        ("/cohost/guide/operate/health", None),
        ("/cohost/nope", None),
        ("/cohost/advanced/testing", None),
        ("/cohost/%00", None),
        ("/cohost/assets/app.abc123.js", None),
        ("/cohost/page.html", Some("*")),
    ] {
        let extra: Vec<(&str, &str)> = inm.map(|v| ("if-none-match", v)).into_iter().collect();
        let g = raw(f.port, "GET", p, &extra, b"").await;
        let h = raw(f.port, "HEAD", p, &extra, b"").await;
        assert_eq!(h.status, g.status, "{p}");
        let strip = |r: &Resp| {
            let mut h: Vec<_> = r
                .headers
                .iter()
                .filter(|(k, _)| !k.eq_ignore_ascii_case("date"))
                // The HTTP layer frames a HEAD 304 with `content-length: 0`; framing is hyper's (DSRV-HTTP-006).
                .filter(|(k, _)| r.status != 304 || !k.eq_ignore_ascii_case("content-length"))
                .cloned()
                .collect();
            h.sort();
            h
        };
        assert_eq!(strip(&h), strip(&g), "{p}");
        assert!(h.body.is_empty(), "{p}");
    }
}

// @spec DASH-SRV-DOCS-011
#[tokio::test]
async fn a_method_other_than_get_or_head_on_a_docs_path_is_the_unknown_route_404_and_a_foreign_origin_is_a_403_first()
 {
    let f = fixture().await;
    for m in ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"] {
        for p in [
            "/cohost/",
            "/cohost",
            "/cohost/page.html",
            "/cohost/%00",
            "/cohost/..%2fsecret.txt",
        ] {
            for h in [vec![], vec![("authorization", "Bearer tok")]] {
                let r = raw(f.port, m, p, &h, b"").await;
                assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{m} {p}");
            }
        }
    }
    let r = raw(
        f.port,
        "POST",
        "/cohost/",
        &[("origin", "http://evil.example")],
        b"",
    )
    .await;
    assert_eq!(r.status, 403);
    let _ = (&f.tmp, &f.listeners);
}
