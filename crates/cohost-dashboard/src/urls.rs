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
