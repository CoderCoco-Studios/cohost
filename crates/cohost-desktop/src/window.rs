//! The address the window opens on (DESK-WIN-001) and the program that opens other addresses (DESK-WV-001).

/// `http://<address>:<port>/`: the `--host` address the full-surface listener is bound to (`127.0.0.1` when none was given), with
/// `0.0.0.0` shown as `127.0.0.1` and `::` as `[::1]`, and an IPv6 address written in brackets.
// @spec DESK-WIN-001
pub fn window_url(host: Option<&str>, port: u16) -> String {
    let shown = match host {
        None | Some("0.0.0.0") => "127.0.0.1".to_string(),
        Some("::") => "[::1]".to_string(),
        Some(h) if h.contains(':') => format!("[{h}]"),
        Some(h) => h.to_string(),
    };
    format!("http://{shown}:{port}/")
}

/// The program that opens an address in the owner's browser: `wslview` when it exists, else `xdg-open` (DESK-WV-001).
// @spec DESK-WV-001
pub fn opener_command(has_wslview: bool) -> &'static str {
    if has_wslview { "wslview" } else { "xdg-open" }
}
