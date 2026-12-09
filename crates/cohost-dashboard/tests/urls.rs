//! The default service addresses, read as `envOr` reads them (DSRV-RTE-003).
use cohost_dashboard::urls::service_urls;
use std::collections::HashMap;

fn from(vars: &[(&str, &str)]) -> (String, String, String) {
    let env: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let u = service_urls(|name| env.get(name).cloned());
    (u.tts, u.stt, u.ollama)
}

// @spec DSRV-RTE-003
#[test]
fn an_unset_variable_gives_the_loopback_default() {
    assert_eq!(
        from(&[]),
        (
            "http://127.0.0.1:8880".into(),
            "http://127.0.0.1:8000".into(),
            "http://127.0.0.1:11434".into()
        )
    );
}

// @spec DSRV-RTE-003
#[test]
fn a_set_variable_gives_its_value_and_an_empty_one_counts_as_unset() {
    let (tts, stt, ollama) = from(&[
        ("TTS_URL", "http://tts:1"),
        ("STT_URL", ""),
        ("OLLAMA_URL", " "),
    ]);
    assert_eq!(
        (tts.as_str(), stt.as_str(), ollama.as_str()),
        ("http://tts:1", "http://127.0.0.1:8000", " ")
    );
}
