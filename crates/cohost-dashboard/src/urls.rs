//! The default addresses of the services the egress route names, read from the environment as `envOr` reads it (DSRV-RTE-003).
use cohost_config::egress::ServiceUrls;

/// `TTS_URL`, `STT_URL` and `OLLAMA_URL` through `get`; a variable that is empty counts as unset.
// @spec DSRV-RTE-003
pub fn service_urls(_get: impl Fn(&str) -> Option<String>) -> ServiceUrls {
    unimplemented!("DSRV-RTE-003")
}

/// The process's environment.
pub fn service_urls_from_env() -> ServiceUrls {
    service_urls(|name| std::env::var(name).ok())
}
