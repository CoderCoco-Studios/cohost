//! What the webview may do: where it may navigate, what happens to any other address, and the content security policy it runs
//! under (DESK-WV-001, DESK-WV-003, DESK-WV-004, DESK-WV-006).

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Navigation {
    /// The address is on the server's origin: the window goes there.
    Stay,
    /// An http or https address of another origin: the owner's browser opens it and the window stays where it is.
    Browser(String),
    /// Any other address (a file, a script, a custom scheme, text that is no address): nothing happens.
    Drop,
}

pub struct Policy {
    origin: Url,
}

impl Policy {
    /// The policy for the window's address (`http://<host>:<port>/`).
    pub fn new(window_url: &str) -> Result<Self, String> {
        let origin = Url::parse(window_url).map_err(|e| format!("not an address: {e}"))?;
        if origin.scheme() != "http" || origin.host_str().is_none() {
            return Err("the window's address is not an http address".into());
        }
        Ok(Self { origin })
    }

    /// What to do with a navigation to `target`.
    // @spec DESK-WV-001, DESK-WV-004
    pub fn decide(&self, target: &str) -> Navigation {
        let Ok(url) = Url::parse(target.trim()) else {
            return Navigation::Drop;
        };
        if url.scheme() != "http" && url.scheme() != "https" {
            return Navigation::Drop;
        }
        if url.origin() == self.origin.origin() {
            Navigation::Stay
        } else {
            Navigation::Browser(url.to_string())
        }
    }

    /// A page's request for a new window (`window.open`, `target=_blank`) is a navigation of the one window.
    // @spec DESK-WV-006
    pub fn new_window(&self, target: &str) -> Navigation {
        self.decide(target)
    }

    /// The policy the window runs under: scripts, styles, frames and fetches from the origin alone, a WebSocket to it, and `data:`
    /// and `blob:` for images and media only.
    // @spec DESK-WV-003
    pub fn content_security_policy(&self) -> String {
        let http = self.origin.origin().ascii_serialization();
        let ws = http.replacen("http://", "ws://", 1);
        format!(
            "default-src 'none'; script-src {http}; style-src {http}; frame-src {http}; connect-src {http} {ws}; img-src {http} data: blob:; media-src {http} data: blob:"
        )
    }
}
