//! The default service addresses, read as `envOr` reads them (DSRV-RTE-003).
use cohost_dashboard::urls::service_urls;
mod common;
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

fn voice(vars: &[(&str, &str)]) -> String {
    let env: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    cohost_dashboard::urls::voice_url(|name| env.get(name).cloned())
}

// @spec DSRV-RTE-006, DASH-SRV-SINK-004
#[test]
fn the_voice_address_is_voice_url_else_the_loopback_address_and_voice_port_default_8700() {
    assert_eq!(voice(&[]), "http://127.0.0.1:8700");
    assert_eq!(voice(&[("VOICE_PORT", "9000")]), "http://127.0.0.1:9000");
    assert_eq!(
        voice(&[("VOICE_URL", "http://voice:8700"), ("VOICE_PORT", "9000")]),
        "http://voice:8700"
    );
    assert_eq!(
        voice(&[("VOICE_URL", ""), ("VOICE_PORT", "")]),
        "http://127.0.0.1:8700",
        "empty counts as unset"
    );
}

/// What the start of the server logs about the service addresses `vars` sets.
fn warnings(vars: &[(&str, &str)]) -> (Vec<serde_json::Value>, String) {
    let env: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, log) = common::logged(dir.path());
    tracing::dispatcher::with_default(&dispatch, || {
        cohost_dashboard::urls::warn_unusable(|name| env.get(name).cloned())
    });
    (log.entries(), log.text())
}

// @spec DSRV-UP-012
#[test]
fn an_address_the_client_cannot_use_is_one_warning_naming_its_variable_and_why_and_never_its_credentials()
 {
    let (entries, text) = warnings(&[
        ("TTS_URL", "https://tts.example:8880"),
        ("OLLAMA_URL", "http://alice:s3cret@ollama:11434"),
        ("VOICE_URL", "ftp://voice:8700"),
    ]);
    let msgs: Vec<String> = entries
        .iter()
        .map(|e| e["msg"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(msgs.len(), 3, "{text}");
    for (var, why) in [
        ("TTS_URL", "https is not supported"),
        ("OLLAMA_URL", "user name or a password"),
        ("VOICE_URL", "scheme is ftp"),
    ] {
        let hits: Vec<_> = msgs.iter().filter(|m| m.contains(var)).collect();
        assert_eq!(hits.len(), 1, "{var}: {msgs:?}");
        assert!(hits[0].contains(why), "{var}: {}", hits[0]);
    }
    assert!(entries.iter().all(|e| e["level"] == 40), "{text}");
    for secret in ["alice", "s3cret"] {
        assert!(!text.contains(secret), "{secret} reached the log: {text}");
    }
}

// @spec DSRV-UP-012
#[test]
fn a_voice_address_built_from_a_port_that_is_no_port_names_voice_port_and_a_usable_address_logs_nothing()
 {
    let (entries, text) = warnings(&[("VOICE_PORT", "abc")]);
    assert_eq!(entries.len(), 1, "{text}");
    let msg = entries[0]["msg"].as_str().unwrap();
    assert!(
        msg.contains("VOICE_PORT") && msg.contains("not a URL"),
        "{msg}"
    );
    let (entries, text) = warnings(&[
        ("TTS_URL", "http://tts:8880"),
        ("OLLAMA_URL", "http://127.0.0.1:11434"),
        ("STT_URL", "https://stt.example"),
    ]);
    assert!(
        entries.is_empty(),
        "the speech-to-text address is never requested: {text}"
    );
    let (entries, _) = warnings(&[]);
    assert!(entries.is_empty());
}
