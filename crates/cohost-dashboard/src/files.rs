//! The UI bundle and the docs site, read from disk (DASH-SRV-HTTP-001, DASH-SRV-BUILD-001 to -005, DASH-SRV-DOCS-001 to -011).
use crate::guards::{Target, latin1};
use crate::routes::Fail;
use axum::body::Body;
use axum::http::header::IF_NONE_MATCH;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use cohost_control::util::js_trim;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Content types by extension (DASH-SRV-DOCS-005); the docs site and the UI bundle share them.
const TYPES: &[(&str, &str)] = &[
    (".html", "text/html; charset=utf-8"),
    (".js", "text/javascript; charset=utf-8"),
    (".mjs", "text/javascript; charset=utf-8"),
    (".css", "text/css; charset=utf-8"),
    (".json", "application/json"),
    (".svg", "image/svg+xml"),
    (".woff2", "font/woff2"),
    (".png", "image/png"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".webp", "image/webp"),
    (".ico", "image/x-icon"),
    (".txt", "text/plain; charset=utf-8"),
];

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const HTML: &str = "text/html; charset=utf-8";
const PLAIN: &str = "text/plain; charset=utf-8";

/// The page `GET /` answers in a checkout while the bundle is missing: loads nothing, names the command that builds it.
const UI_NOT_BUILT: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Dashboard not built</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:4rem auto;padding:0 1rem}code{background:#8882;padding:.1em .3em;border-radius:4px}</style></head>
<body><h1>Dashboard not built</h1>
<p>The dashboard's web page has not been built yet. Run <code>mise run build</code> in the repository, then reload this page.</p>
<p><code>mise run app</code> builds it each time it starts.</p></body></html>
"##;

/// The page `GET /` answers in an installed app while the bundle is missing: loads nothing, says the install is incomplete.
const UI_NOT_INSTALLED: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Dashboard not built</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:4rem auto;padding:0 1rem}</style></head>
<body><h1>Dashboard not built</h1>
<p>The app's files are incomplete: its dashboard page is missing. Install the release again, then start the app.</p></body></html>
"##;

/// The docs site's page while it is not built: loads nothing, names the command that builds it.
const DOCS_NOT_BUILT: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Docs not built</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:4rem auto;padding:0 1rem}code{background:#8882;padding:.1em .3em;border-radius:4px}</style></head>
<body><h1>Docs not built</h1>
<p>The docs site has not been built yet. Run <code>mise run docs:build</code> in the repository, then reload this page.</p>
<p><code>mise run app</code> builds them when it starts.</p></body></html>
"##;

// ------------------------------------------------------------------------------------------------------------------ paths

/// `path.resolve(base, rel)`: `rel` against `base` (itself when `rel` is absolute), `.`, `..` and empty parts folded away and no
/// trailing slash, with nothing read from disk.
fn resolve(base: &Path, rel: &str) -> PathBuf {
    let mut parts: Vec<String> = Vec::new();
    let walk = |text: &str, parts: &mut Vec<String>| {
        for p in text.split('/') {
            match p {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other.to_string()),
            }
        }
    };
    if rel.starts_with('/') {
        walk(rel, &mut parts);
    } else {
        for c in base.components() {
            match c {
                Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
                Component::ParentDir => {
                    parts.pop();
                }
                _ => {}
            }
        }
        walk(rel, &mut parts);
    }
    let mut out = PathBuf::from("/");
    out.extend(parts);
    out
}

/// A directory as an absolute, folded path.
fn root_of(dir: &Path) -> PathBuf {
    let abs = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    resolve(Path::new("/"), &abs.to_string_lossy())
}

fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
}

fn real(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}

/// `p` is `root` or lies under it, compared as text as the Node server does.
fn inside(root: &Path, p: &Path) -> bool {
    let (root, p) = (root.to_string_lossy(), p.to_string_lossy());
    p == root || p.starts_with(&format!("{root}/"))
}

/// The extension as `path.extname` gives it: from the last dot of the last part, none for a leading dot alone.
fn extname(file: &Path) -> String {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.rfind('.') {
        Some(i) if i > 0 && name != ".." => name[i..].to_string(),
        _ => String::new(),
    }
}

// ----------------------------------------------------------------------------------------------------------------- answers

fn header(name: &'static str, value: &str) -> Result<(HeaderName, HeaderValue), Fail> {
    HeaderValue::from_str(value)
        .map(|v| (HeaderName::from_static(name), v))
        .map_err(|e| Fail::Error(e.to_string()))
}

/// One answer: the status and headers, and the body unless the request was a `HEAD`.
fn send(
    head: bool,
    status: StatusCode,
    headers: &[(&'static str, String)],
    body: Vec<u8>,
) -> Result<Response, Fail> {
    let mut r = Response::new(if head {
        Body::empty()
    } else {
        Body::from(body)
    });
    *r.status_mut() = status;
    for (k, v) in headers {
        let (k, v) = header(k, v)?;
        r.headers_mut().insert(k, v);
    }
    Ok(r)
}

fn plain(head: bool, status: StatusCode, body: &'static str) -> Result<Response, Fail> {
    send(
        head,
        status,
        &[
            ("content-type", PLAIN.into()),
            ("content-length", body.len().to_string()),
        ],
        body.as_bytes().to_vec(),
    )
}

fn bad_request(head: bool) -> Result<Response, Fail> {
    plain(head, StatusCode::BAD_REQUEST, "bad request")
}

fn not_built(head: bool, page: &'static str) -> Result<Response, Fail> {
    send(
        head,
        StatusCode::SERVICE_UNAVAILABLE,
        &[
            ("content-type", HTML.into()),
            ("cache-control", "no-store".into()),
            ("content-length", page.len().to_string()),
        ],
        page.as_bytes().to_vec(),
    )
}

/// The weak etag of a file: its size and its mtime in whole milliseconds, in hex.
fn etag_of(meta: &std::fs::Metadata) -> String {
    let ms = match meta.modified().ok().map(|t| t.duration_since(UNIX_EPOCH)) {
        Some(Ok(d)) => (d.as_secs() as f64 * 1000.0 + f64::from(d.subsec_nanos()) / 1e6).floor(),
        Some(Err(e)) => {
            let d = e.duration();
            -((d.as_secs() as f64 * 1000.0 + f64::from(d.subsec_nanos()) / 1e6).ceil())
        }
        None => 0.0,
    };
    let hex = if ms < 0.0 {
        format!("-{:x}", (-ms) as u64)
    } else {
        format!("{:x}", ms as u64)
    };
    format!("W/\"{:x}-{hex}\"", meta.len())
}

/// Answers one regular file: read whole before the status is written (a failed read is still a 500), with `content-type`,
/// `content-length`, `nosniff`, a weak size-and-mtime etag, `immutable` caching for a file under `assets/` and `no-cache`
/// otherwise, and a 304 when `If-None-Match` lists the etag or is `*`.
// @spec DASH-SRV-DOCS-005, DASH-SRV-DOCS-006, DASH-SRV-BUILD-003
fn serve_file(headers: &HeaderMap, head: bool, root: &Path, file: &Path) -> Result<Response, Fail> {
    let body = std::fs::read(file).map_err(|e| Fail::io(&e, "open", file))?;
    let meta = std::fs::metadata(file).map_err(|e| Fail::io(&e, "stat", file))?;
    let etag = etag_of(&meta);
    let relative = file.strip_prefix(root).ok();
    let under_assets = relative.is_some_and(|r| {
        r.components().count() > 1
            && r.components()
                .next()
                .is_some_and(|c| c.as_os_str() == "assets")
    });
    let cache = if under_assets { IMMUTABLE } else { "no-cache" };
    let inm: Vec<String> = headers.get_all(IF_NONE_MATCH).iter().map(latin1).collect();
    let bare = |t: &str| {
        let t = js_trim(t);
        t.strip_prefix("W/").unwrap_or(t).to_string()
    };
    if !inm.is_empty() {
        let inm = inm.join(", ");
        if js_trim(&inm) == "*" || inm.split(',').any(|t| bare(t) == bare(&etag)) {
            return send(
                head,
                StatusCode::NOT_MODIFIED,
                &[("etag", etag), ("cache-control", cache.into())],
                Vec::new(),
            );
        }
    }
    let kind = TYPES
        .iter()
        .find(|(ext, _)| *ext == extname(file).to_lowercase())
        .map_or("application/octet-stream", |(_, k)| k);
    send(
        head,
        StatusCode::OK,
        &[
            ("content-type", kind.into()),
            ("content-length", body.len().to_string()),
            ("x-content-type-options", "nosniff".into()),
            ("etag", etag),
            ("cache-control", cache.into()),
        ],
        body,
    )
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

// -------------------------------------------------------------------------------------------------------------------- the UI

/// The page's Content-Security-Policy (DASH-SRV-HTTP-025): its own origin for scripts, styles, frames and fetches, each inline
/// script of the page by its SHA-256 hash, WebSockets to the host the page was asked for, and `data:` and `blob:` for images and
/// media only. The app's window loads the page from this server, so this header is the policy it runs under (desktop-app
/// DESK-WV-003), and a browser gets the same one.
// @spec DASH-SRV-HTTP-025
fn page_policy(page: &str, headers: &HeaderMap) -> String {
    use base64::Engine;
    use sha2::Digest;
    let hashes: String = inline_scripts(page)
        .into_iter()
        .map(|script| {
            let digest = sha2::Sha256::digest(script.as_bytes());
            format!(
                " 'sha256-{}'",
                base64::engine::general_purpose::STANDARD.encode(digest)
            )
        })
        .collect();
    // Only a plain host and port is written into the policy: anything else could add sources of its own.
    let socket = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .filter(|h| {
            !h.is_empty()
                && h.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        })
        .map(|h| format!(" ws://{h}"))
        .unwrap_or_default();
    format!(
        "default-src 'none'; script-src 'self'{hashes}; style-src 'self'; frame-src 'self'; connect-src 'self'{socket}; img-src 'self' data: blob:; media-src 'self' data: blob:"
    )
}

/// The text of each `<script>` element of `page` that has no `src` attribute, in page order. Tag and attribute names match in
/// any case, as HTML reads them.
fn inline_scripts(page: &str) -> Vec<&str> {
    let lower = page.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<script") {
        let open = at + i;
        let name_end = open + "<script".len();
        // `<scripts>` or `<script-x>` is another element.
        if !lower[name_end..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace() || c == '/')
        {
            at = name_end;
            continue;
        }
        let Some(gt) = lower[name_end..].find('>') else {
            break;
        };
        let attrs = &lower[name_end..name_end + gt];
        let body_start = name_end + gt + 1;
        let Some(close) = lower[body_start..].find("</script") else {
            break;
        };
        let has_src = attrs
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .any(|a| a == "src" || a.starts_with("src="));
        if !has_src {
            out.push(&page[body_start..body_start + close]);
        }
        at = body_start + close;
    }
    out
}

/// The UI's own requests: `GET /` and `GET`/`HEAD` for `/assets/*` and `/favicon.svg`. `None` for anything else.
// @spec DASH-SRV-HTTP-001, DASH-SRV-BUILD-003, DASH-SRV-BUILD-004, DASH-SRV-BUILD-005
pub fn handle_ui(
    dir: &Path,
    installed: bool,
    cohost_name: &str,
    method: &Method,
    headers: &HeaderMap,
    target: &Target,
) -> Option<Result<Response, Fail>> {
    let path = target.path.as_str();
    let root = root_of(dir);
    if path == "/" {
        if method != Method::GET {
            return None;
        }
        let index = root.join("index.html");
        if !is_file(&index) {
            let page = if installed {
                UI_NOT_INSTALLED
            } else {
                UI_NOT_BUILT
            };
            return Some(not_built(false, page));
        }
        let page = match std::fs::read(&index) {
            // Read as UTF-8 text the way the Node server reads it: a byte that is not UTF-8 becomes U+FFFD.
            Ok(bytes) => String::from_utf8_lossy(&bytes)
                .replace("__COHOST_NAME__", &escape_html(cohost_name))
                .into_bytes(),
            Err(e) => return Some(Err(Fail::io(&e, "open", &index))),
        };
        let policy = page_policy(&String::from_utf8_lossy(&page), headers);
        return Some(send(
            false,
            StatusCode::OK,
            &[
                ("content-type", HTML.into()),
                ("cache-control", "no-cache".into()),
                ("content-length", page.len().to_string()),
                ("content-security-policy", policy),
            ],
            page,
        ));
    }
    if path != "/favicon.svg" && !path.starts_with("/assets/") {
        return None;
    }
    if method != Method::GET && method != Method::HEAD {
        return None;
    }
    let head = method == Method::HEAD;
    let rel = crate::js::decode_uri_component(&path[1..]).unwrap_or_else(|| "\0".into());
    if rel.contains('\0') {
        return Some(bad_request(head));
    }
    let file = resolve(&root, &rel);
    let rp = real(&file);
    let real_root = real(&root).unwrap_or_else(|| root.clone());
    if !inside(&root, &file) || !rp.is_some_and(|rp| inside(&real_root, &rp)) || !is_file(&file) {
        return Some(plain(head, StatusCode::NOT_FOUND, "not found"));
    }
    Some(serve_file(headers, head, &root, &file))
}

// ------------------------------------------------------------------------------------------------------------------ the docs

#[derive(PartialEq, Eq)]
enum Where {
    Ok,
    Outside,
    Missing,
}

/// `GET`/`HEAD` for `/cohost` and `/cohost/...` from the built docs; `None` for anything else.
// @spec DASH-SRV-DOCS-001, DASH-SRV-DOCS-002, DASH-SRV-DOCS-003, DASH-SRV-DOCS-004, DASH-SRV-DOCS-005, DASH-SRV-DOCS-006, DASH-SRV-DOCS-007, DASH-SRV-DOCS-008, DASH-SRV-DOCS-009, DASH-SRV-DOCS-010, DASH-SRV-DOCS-011
pub fn handle_docs(
    dir: &Path,
    method: &Method,
    headers: &HeaderMap,
    target: &Target,
) -> Option<Result<Response, Fail>> {
    let path = target.path.as_str();
    if path != "/cohost" && !path.starts_with("/cohost/") {
        return None;
    }
    if method != Method::GET && method != Method::HEAD {
        return None; // the catch-all 404 answers it
    }
    let head = method == Method::HEAD;
    let root = root_of(dir);

    // 1. Built?
    if !is_file(&root.join("index.html")) {
        return Some(not_built(head, DOCS_NOT_BUILT));
    }

    // 2. Decode and guard.
    let remainder = if path == "/cohost" {
        ""
    } else {
        &path["/cohost/".len()..]
    };
    let rem = crate::js::decode_uri_component(remainder).unwrap_or_else(|| "\0".into());
    if rem.contains('\0') {
        return Some(bad_request(head));
    }

    let real_root = real(&root).unwrap_or_else(|| root.clone());
    let not_found = || -> Result<Response, Fail> {
        let page = root.join("404.html");
        if real(&page).is_some_and(|rp| inside(&real_root, &rp)) && is_file(&page) {
            let body = std::fs::read(&page).map_err(|e| Fail::io(&e, "open", &page))?;
            return send(
                head,
                StatusCode::NOT_FOUND,
                &[
                    ("content-type", HTML.into()),
                    ("content-length", body.len().to_string()),
                    ("x-content-type-options", "nosniff".into()),
                    ("cache-control", "no-cache".into()),
                ],
                body,
            );
        }
        plain(head, StatusCode::NOT_FOUND, "not found")
    };

    let target_path = resolve(&root, &rem);
    if !inside(&root, &target_path) {
        return Some(not_found());
    }
    let check = |p: &Path| {
        if !inside(&root, p) {
            return Where::Outside;
        }
        match real(p) {
            None => Where::Missing,
            Some(rp) if inside(&real_root, &rp) => Where::Ok,
            Some(_) => Where::Outside,
        }
    };

    // 3. Resolve.
    let slash = if rem.is_empty() {
        path == "/cohost/"
    } else {
        rem.ends_with('/')
    };
    let candidates: Vec<PathBuf> = if path == "/cohost" {
        Vec::new()
    } else if slash {
        vec![resolve(&target_path, "index.html")]
    } else {
        let mut with_html = target_path.clone().into_os_string();
        with_html.push(".html");
        vec![target_path.clone(), PathBuf::from(with_html)]
    };
    for c in &candidates {
        match check(c) {
            Where::Outside => return Some(not_found()),
            Where::Ok if is_file(c) => return Some(serve_file(headers, head, &root, c)),
            _ => {}
        }
    }
    if !slash {
        let idx = resolve(&target_path, "index.html");
        let (dir_state, idx_state) = (check(&target_path), check(&idx));
        if dir_state == Where::Outside || idx_state == Where::Outside {
            return Some(not_found());
        }
        if dir_state == Where::Ok
            && idx_state == Where::Ok
            && is_file(&idx)
            && std::fs::metadata(&target_path).is_ok_and(|m| m.is_dir())
        {
            let location = format!("{path}/{}", target.search);
            return Some(send(
                head,
                StatusCode::MOVED_PERMANENTLY,
                &[("location", location), ("content-length", "0".into())],
                Vec::new(),
            ));
        }
    }
    Some(not_found())
}

// ------------------------------------------------------------------------------------------------------------- the avatar page

/// The renderer page's Content-Security-Policy: its own script and style, `blob:` and `data:` images and fetches, nothing else
/// (DASH-AV-AVP-002).
const AVATAR_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' blob: data:; connect-src 'self' blob: data:; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";

/// The not-built page loads nothing: its one style is inline, and no script, image or frame is allowed (DASH-AV-AVP-001).
const AVATAR_NOT_BUILT_CSP: &str =
    "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'self'";

/// The page `GET /avatar` answers while the renderer page is not built: loads nothing, names the command that builds it.
const AVATAR_NOT_BUILT: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Avatar renderer not built</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:4rem auto;padding:0 1rem}code{background:#8882;padding:.1em .3em;border-radius:4px}</style></head>
<body><h1>Avatar renderer not built</h1>
<p>The avatar renderer page has not been built yet. Run <code>mise run build</code> in the repository, then reload this page.</p></body></html>
"##;

/// `GET`/`HEAD /avatar`: the built `avatar.html`, read on each request as the bytes the file holds, with the fixed Content-Security-Policy,
/// or the 503 not-built page when it is not a regular file. Served on both listeners. `None` for anything else.
// @spec DASH-AV-AVP-001, DASH-AV-AVP-002, DSRV-RTE-096
pub fn handle_avatar_page(
    dir: &Path,
    method: &Method,
    target: &Target,
) -> Option<Result<Response, Fail>> {
    if target.path != "/avatar" || (method != Method::GET && method != Method::HEAD) {
        return None;
    }
    let head = method == Method::HEAD;
    let file = root_of(dir).join("avatar.html");
    if !is_file(&file) {
        return Some(send(
            head,
            StatusCode::SERVICE_UNAVAILABLE,
            &[
                ("content-type", HTML.into()),
                ("cache-control", "no-store".into()),
                ("content-length", AVATAR_NOT_BUILT.len().to_string()),
                ("x-content-type-options", "nosniff".into()),
                ("content-security-policy", AVATAR_NOT_BUILT_CSP.into()),
            ],
            AVATAR_NOT_BUILT.as_bytes().to_vec(),
        ));
    }
    let body = match std::fs::read(&file) {
        Ok(body) => body,
        Err(e) => return Some(Err(Fail::io(&e, "open", &file))),
    };
    Some(send(
        head,
        StatusCode::OK,
        &[
            ("content-type", HTML.into()),
            ("cache-control", "no-cache".into()),
            ("content-length", body.len().to_string()),
            ("content-security-policy", AVATAR_CSP.into()),
            ("x-content-type-options", "nosniff".into()),
        ],
        body,
    ))
}
