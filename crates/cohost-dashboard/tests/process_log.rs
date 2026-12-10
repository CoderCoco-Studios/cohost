//! The process's one logging sink (DSRV-START-014, DSRV-PROC-011): installing a second sink replaces the first as the process's
//! output and as the one that logs a panic. The global default and the panic hook are per process, so this binary holds one test.
mod common;
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

fn sink(dir: &Path, level: &str) -> (Arc<Sink>, Arc<common::Capture>) {
    let out = Arc::new(common::Capture::default());
    let sink = Sink::new(SinkOptions::new(
        "dashboard",
        LoggingSettings::from_section(Some(&json!({"terminal": "json", "level": level}))),
        dir.to_path_buf(),
        out.clone(),
    ));
    (sink, out)
}

// @spec DSRV-START-014, DSRV-START-022, DSRV-PROC-011, CFG-LOG-023
#[test]
fn a_second_installed_sink_replaces_the_first_as_the_process_output_and_the_panic_log() {
    let dir = tempfile::tempdir().unwrap();
    let (first, first_out) = sink(dir.path(), "info");
    first.install();
    tracing::info!("one");
    assert_eq!(first_out.entries().len(), 1, "{}", first_out.text());

    // The settings of a store that recovery made usable: warn and above only.
    let (second, second_out) = sink(dir.path(), "warn");
    second.install();
    tracing::info!("two");
    tracing::warn!("three");
    // A thread that logs under no scoped subscriber meets the global default too.
    std::thread::spawn(|| {
        tracing::info!("four");
        tracing::error!("five");
    })
    .join()
    .unwrap();
    let msgs: Vec<String> = second_out
        .entries()
        .iter()
        .map(|e| e["msg"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(msgs, ["three", "five"], "{}", second_out.text());
    assert_eq!(
        first_out.entries().len(),
        1,
        "the first sink wrote nothing more"
    );

    // A panic is one `fatal` line, written by the sink that is installed.
    let joined = std::thread::spawn(|| panic!("the panic of a test")).join();
    assert!(joined.is_err());
    let fatal: Vec<_> = second_out
        .entries()
        .into_iter()
        .filter(|e| e["level"] == 60)
        .collect();
    assert_eq!(fatal.len(), 1, "{}", second_out.text());
    assert_eq!(fatal[0]["msg"], "uncaught exception");
    assert_eq!(fatal[0]["err"]["message"], "the panic of a test");
    assert_eq!(first_out.entries().len(), 1, "{}", first_out.text());
}
