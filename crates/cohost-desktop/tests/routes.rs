//! The handler for the paths under `/app/` (DESK-PROC-006 to -008, -012, -013, -020), driven as the server drives it: an `AppRequest` in,
//! an `AppResponse` out. The window is a double that counts raises.
mod common;
use cohost_dashboard::embed::{AppRequest, AppResponse};
use cohost_desktop::nonce::RaiseNonce;
use cohost_desktop::routes::{IDENTITY_BODY, app_handler};
use common::{counting, raised};
use hyper::http::{HeaderMap, HeaderValue, Method, StatusCode};
use tokio::sync::mpsc::UnboundedReceiver;

fn request(method: Method, path: &str, headers: &[(&'static str, &str)]) -> AppRequest {
    let mut h = HeaderMap::new();
    for (k, v) in headers {
        h.append(*k, HeaderValue::from_str(v).unwrap());
    }
    AppRequest {
        method,
        path: path.into(),
        query: String::new(),
        headers: h,
        body: Vec::new(),
    }
}

/// A case: what it is, the nonce the app holds, the headers sent.
type Case = (
    &'static str,
    Option<RaiseNonce>,
    Vec<(&'static str, String)>,
);

/// The nonce is only ever read from a file here, as a second launch reads it.
fn nonce_and_text() -> (RaiseNonce, String) {
    let dir = tempfile::tempdir().unwrap();
    let held = cohost_desktop::nonce::publish(Ok(dir.path().to_path_buf()), &|_| {});
    let text = std::fs::read_to_string(cohost_desktop::nonce::nonce_path(dir.path())).unwrap();
    (held.nonce().unwrap().clone(), text)
}

async fn ask(nonce: Option<RaiseNonce>, req: AppRequest) -> (AppResponse, UnboundedReceiver<()>) {
    let (window, rx) = counting();
    let handler = app_handler(nonce, window);
    (handler(req).await, rx)
}

// @spec DESK-PROC-006
#[tokio::test]
async fn identity_answers_the_fixed_json_with_200_and_needs_no_nonce_or_session() {
    for nonce in [None, Some(nonce_and_text().0)] {
        let (r, mut rx) = ask(nonce, request(Method::GET, "/app/identity", &[])).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(r.body, br#"{"app":"cohost-desktop"}"#);
        assert_eq!(IDENTITY_BODY.as_bytes(), r.body);
        assert_eq!(raised(&mut rx), 0);
    }
}

// @spec DESK-PROC-012
#[tokio::test]
async fn a_raise_with_an_origin_header_is_refused_whatever_its_value_even_with_the_right_nonce() {
    let (nonce, text) = nonce_and_text();
    for origin in ["http://127.0.0.1:3000", "null", "", "https://evil.example"] {
        let (r, mut rx) = ask(
            Some(nonce.clone()),
            request(
                Method::POST,
                "/app/raise",
                &[("x-cohost-raise", &text), ("origin", origin)],
            ),
        )
        .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "origin {origin:?}");
        assert_eq!(raised(&mut rx), 0);
    }
}

// @spec DESK-PROC-013
#[tokio::test]
async fn a_raise_without_the_header_with_a_wrong_one_or_with_no_nonce_held_is_refused() {
    let (nonce, text) = nonce_and_text();
    let (_, other) = nonce_and_text();
    let mut cases: Vec<Case> = vec![
        ("no header", Some(nonce.clone()), vec![]),
        (
            "wrong",
            Some(nonce.clone()),
            vec![("x-cohost-raise", other)],
        ),
        (
            "empty",
            Some(nonce.clone()),
            vec![("x-cohost-raise", String::new())],
        ),
        (
            "prefix",
            Some(nonce.clone()),
            vec![("x-cohost-raise", text[..text.len() - 1].to_string())],
        ),
        (
            "longer",
            Some(nonce.clone()),
            vec![("x-cohost-raise", format!("{text}x"))],
        ),
        (
            "no nonce held, header sent",
            None,
            vec![("x-cohost-raise", text.clone())],
        ),
        ("no nonce held, no header", None, vec![]),
        (
            "no nonce held, empty header",
            None,
            vec![("x-cohost-raise", String::new())],
        ),
    ];
    cases.push((
        "the nonce twice",
        Some(nonce.clone()),
        vec![("x-cohost-raise", text.clone()), ("x-cohost-raise", text)],
    ));
    for (what, n, headers) in cases {
        let hs: Vec<(&'static str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (r, mut rx) = ask(n, request(Method::POST, "/app/raise", &hs)).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{what}");
        assert_eq!(raised(&mut rx), 0, "{what}");
    }
}

// @spec DESK-PROC-007, DESK-PROC-008
#[tokio::test]
async fn a_raise_with_the_nonce_and_no_origin_raises_the_window_once_and_answers_204_with_no_body()
{
    let (nonce, text) = nonce_and_text();
    let (r, mut rx) = ask(
        Some(nonce),
        request(Method::POST, "/app/raise", &[("x-cohost-raise", &text)]),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
    // Decided by the nonce alone: no authorization header or cookie was sent.
    assert_eq!(raised(&mut rx), 1);
}

// @spec DESK-PROC-007
#[tokio::test]
async fn with_no_window_a_raise_answers_204_and_changes_nothing() {
    struct NoWindow;
    impl cohost_desktop::routes::WindowRaiser for NoWindow {
        fn raise(&self) {}
    }
    let (nonce, text) = nonce_and_text();
    let handler = app_handler(Some(nonce), std::sync::Arc::new(NoWindow));
    let r = handler(request(
        Method::POST,
        "/app/raise",
        &[("x-cohost-raise", &text)],
    ))
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(r.body.is_empty());
}

// @spec DESK-PROC-020
#[tokio::test]
async fn every_other_path_or_method_under_app_answers_the_404_of_an_unknown_route() {
    let (nonce, text) = nonce_and_text();
    let with_nonce = [("x-cohost-raise", text.as_str())];
    let cases: Vec<(Method, &str)> = vec![
        (Method::GET, "/app/"),
        (Method::GET, "/app/other"),
        (Method::GET, "/app/identity/"),
        (Method::GET, "/app/identity/more"),
        (Method::GET, "/app/raise"),
        (Method::HEAD, "/app/identity"),
        (Method::POST, "/app/identity"),
        (Method::PUT, "/app/identity"),
        (Method::PUT, "/app/raise"),
        (Method::DELETE, "/app/raise"),
        (Method::OPTIONS, "/app/raise"),
        (Method::HEAD, "/app/raise"),
        (Method::POST, "/app/Raise"),
        (Method::POST, "/app/raise/"),
        (Method::POST, "/app/other"),
    ];
    for (m, p) in cases {
        let (r, mut rx) = ask(Some(nonce.clone()), request(m.clone(), p, &with_nonce)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{m} {p}");
        assert_eq!(r.body, b"not found", "{m} {p}");
        assert_eq!(raised(&mut rx), 0, "{m} {p}");
    }
}

// @spec DESK-PROC-013
#[test]
fn the_nonce_compares_equal_only_to_its_own_text() {
    let (nonce, text) = nonce_and_text();
    assert!(nonce.matches(text.as_bytes()));
    assert!(!nonce.matches(b""));
    assert!(!nonce.matches(&text.as_bytes()[1..]));
    assert!(!nonce.matches(format!("{text}=").as_bytes()));
    let mut flipped = text.clone().into_bytes();
    flipped[0] ^= 1;
    assert!(!nonce.matches(&flipped));
    let mut last = text.into_bytes();
    let n = last.len() - 1;
    last[n] ^= 1;
    assert!(!nonce.matches(&last));
}
