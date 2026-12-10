//! The default addresses of the services the egress route names, read from the environment as `envOr` reads it (DSRV-RTE-003).
use cohost_config::egress::ServiceUrls;

/// `TTS_URL`, `STT_URL` and `OLLAMA_URL` through `get`; a variable that is empty counts as unset.
// @spec DSRV-RTE-003
pub fn service_urls(get: impl Fn(&str) -> Option<String>) -> ServiceUrls {
    let or = |name: &str, fallback: &str| {
        get(name)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| fallback.to_string())
    };
    ServiceUrls {
        tts: or("TTS_URL", "http://127.0.0.1:8880"),
        stt: or("STT_URL", "http://127.0.0.1:8000"),
        ollama: or("OLLAMA_URL", "http://127.0.0.1:11434"),
    }
}

/// The process's environment.
pub fn service_urls_from_env() -> ServiceUrls {
    service_urls(|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
}

/// `VOICE_URL`, else `http://127.0.0.1:` and `VOICE_PORT` (default 8700) through `get`; a variable that is empty counts as unset.
// @spec DSRV-RTE-006
pub fn voice_url(get: impl Fn(&str) -> Option<String>) -> String {
    let or = |name: &str| get(name).filter(|v| !v.is_empty());
    or("VOICE_URL").unwrap_or_else(|| {
        format!(
            "http://127.0.0.1:{}",
            or("VOICE_PORT").unwrap_or_else(|| "8700".into())
        )
    })
}

/// The process's environment.
pub fn voice_url_from_env() -> String {
    voice_url(|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
}

/// Logs one warning for each of the TTS, Ollama and voice addresses the client cannot request, naming the variable it came from
/// and why, and never the address itself (it may hold a password); the speech-to-text address is never requested by this server
/// (DSRV-UP-012). The server logs it once, at start, and each request to the address is refused as ever (DSRV-UP-002).
// @spec DSRV-UP-012
pub fn warn_unusable(get: impl Fn(&str) -> Option<String>) {
    let urls = service_urls(&get);
    let voice_var = if get("VOICE_URL").is_some_and(|v| !v.is_empty()) {
        "VOICE_URL"
    } else {
        "VOICE_PORT"
    };
    for (var, address) in [
        ("TTS_URL", urls.tts),
        ("OLLAMA_URL", urls.ollama),
        (voice_var, voice_url(&get)),
    ] {
        if let Some(why) = crate::upstream::unusable(&address) {
            tracing::warn!(
                variable = var,
                "{var} is not an address this server can request, so every request to that service is refused: {why}"
            );
        }
    }
}

/// `warn_unusable` over the process's environment.
pub fn warn_unusable_from_env() {
    warn_unusable(|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
}
