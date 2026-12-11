//! The address the window opens on (DESK-WIN-001) and the opener the app uses for other addresses (DESK-WV-001).
use cohost_desktop::window::{opener_command, webview_directory, window_url};

// @spec DESK-WIN-001
#[test]
fn the_window_opens_on_the_host_address_and_the_dashboard_port() {
    assert_eq!(window_url(None, 4100), "http://127.0.0.1:4100/");
    assert_eq!(
        window_url(Some("127.0.0.1"), 4100),
        "http://127.0.0.1:4100/"
    );
    assert_eq!(
        window_url(Some("192.168.1.5"), 4000),
        "http://192.168.1.5:4000/"
    );
    assert_eq!(
        window_url(Some("streampc.local"), 4100),
        "http://streampc.local:4100/"
    );
}

// @spec DESK-WIN-001
#[test]
fn an_unspecified_address_is_shown_as_loopback_and_an_ipv6_address_is_bracketed() {
    assert_eq!(window_url(Some("0.0.0.0"), 4100), "http://127.0.0.1:4100/");
    assert_eq!(window_url(Some("::"), 4100), "http://[::1]:4100/");
    assert_eq!(window_url(Some("::1"), 4100), "http://[::1]:4100/");
    assert_eq!(window_url(Some("fe80::1"), 4100), "http://[fe80::1]:4100/");
}

// @spec DESK-WV-001
#[test]
fn the_opener_is_wslview_when_it_exists_and_xdg_open_otherwise() {
    assert_eq!(opener_command(true), "wslview");
    assert_eq!(opener_command(false), "xdg-open");
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}

// @spec DESK-WV-007
#[test]
fn the_webview_keeps_its_storage_in_app_webview_below_the_data_directory() {
    assert_eq!(
        webview_directory(std::path::Path::new("/data/cohost")),
        std::path::PathBuf::from("/data/cohost/app/webview")
    );
}
