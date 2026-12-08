//! The logging sink (DSRV-PROC-001): the TypeScript logger's lines on standard output and `<data dir>/logs/<service>.log`.
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Arc;

/// The target of a `fatal!` event.
pub const FATAL_TARGET: &str = "cohost_dashboard::fatal";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Terminal {
    Pretty,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSettings {
    pub enabled: bool,
    pub max_size_mb: u64,
    pub max_files: u64,
}

/// `None` is `silent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingSettings {
    pub level: Option<Level>,
    pub terminal: Terminal,
    pub file: FileSettings,
}

impl LoggingSettings {
    pub fn from_section(_section: Option<&Value>) -> Self {
        todo!()
    }
}

pub trait TerminalOut: Send + Sync {
    fn write(&self, text: &str);
    fn is_tty(&self) -> bool;
}

pub struct SinkOptions {
    pub service: String,
    pub settings: LoggingSettings,
    pub data_dir: PathBuf,
    pub file: bool,
    pub out: Arc<dyn TerminalOut>,
    pub pid: u32,
    pub hostname: String,
    pub clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    pub local_clock: fn(i64) -> String,
    pub no_color: bool,
}

impl SinkOptions {
    pub fn new(_service: &str, _settings: LoggingSettings, _data_dir: PathBuf, _out: Arc<dyn TerminalOut>) -> Self {
        todo!()
    }
}

pub struct Sink;

impl Sink {
    pub fn new(_o: SinkOptions) -> Arc<Sink> {
        todo!()
    }
    pub fn emit(&self, _level: Level, _fields: &Map<String, Value>, _msg: &str) {
        todo!()
    }
    pub fn dispatch(self: &Arc<Self>) -> tracing::Dispatch {
        todo!()
    }
    pub fn log_panic(&self, _message: &str, _location: Option<&str>) {
        todo!()
    }
}

pub fn redact(_value: &Value) -> Value {
    todo!()
}

pub fn escape_terminal(_text: &str) -> String {
    todo!()
}

pub fn format_pretty(_line: &str, _colour: bool, _clock: &dyn Fn(i64) -> String) -> String {
    todo!()
}

pub fn local_clock(_epoch_ms: i64) -> String {
    todo!()
}

pub struct LogFile;

impl LogFile {
    pub fn new(_dir: PathBuf, _service: &str, _max_bytes: u64, _max_files: u64, _warn: Box<dyn Fn(&str) + Send + Sync>) -> Self {
        todo!()
    }
    pub fn write(&mut self, _line: &str) {
        todo!()
    }
}
