//! The logging sink (DSRV-PROC-001): the TypeScript logger's lines for the service, on standard output and in
//! `<data dir>/logs/<service>.log`, written before the logging call returns. Entries come in through `tracing`, with a
//! subscriber of this module's own, or through `Sink::emit`.
mod file;
mod json;
mod pretty;

pub use file::LogFile;
pub use pretty::{escape_terminal, format_pretty, local_clock};

use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Metadata, Subscriber};

/// The target of a `fatal!` event.
pub const FATAL_TARGET: &str = "cohost_dashboard::fatal";

const CENSOR: &str = "[Redacted]";
/// The field names whose values are censored, compared lower-cased (CFG-LOG-024).
const REDACTED_KEYS: [&str; 7] = [
    "token",
    "authorization",
    "password",
    "api_key",
    "apikey",
    "secret",
    "cookie",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl Level {
    /// pino's number for the level.
    fn number(self) -> u8 {
        match self {
            Level::Trace => 10,
            Level::Debug => 20,
            Level::Info => 30,
            Level::Warn => 40,
            Level::Error => 50,
            Level::Fatal => 60,
        }
    }

    fn of(meta: &Metadata<'_>) -> Level {
        if meta.target() == FATAL_TARGET {
            return Level::Fatal;
        }
        match *meta.level() {
            tracing::Level::TRACE => Level::Trace,
            tracing::Level::DEBUG => Level::Debug,
            tracing::Level::INFO => Level::Info,
            tracing::Level::WARN => Level::Warn,
            _ => Level::Error,
        }
    }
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

/// The `logging` section of the settings: `level` is `None` for `silent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingSettings {
    pub level: Option<Level>,
    pub terminal: Terminal,
    pub file: FileSettings,
}

impl Default for LoggingSettings {
    fn default() -> Self {
        LoggingSettings {
            level: Some(Level::Info),
            terminal: Terminal::Pretty,
            file: FileSettings {
                enabled: true,
                max_size_mb: 10,
                max_files: 3,
            },
        }
    }
}

/// A key written with no value (`null`, or an empty string for a choice or a number) takes its default; `Err` is a value the
/// schema refuses.
fn present(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null() && v.as_str() != Some(""))
}

fn whole(v: &Value, min: u64, max: u64) -> Result<u64, ()> {
    let n = v.as_f64().ok_or(())?;
    if n.fract() != 0.0 || n < min as f64 || n > max as f64 {
        return Err(());
    }
    Ok(n as u64)
}

impl LoggingSettings {
    fn parse(section: &Value) -> Result<Self, ()> {
        let mut s = LoggingSettings::default();
        let Value::Object(m) = section else {
            return Err(());
        };
        if let Some(v) = present(m.get("level")) {
            s.level = match v.as_str().ok_or(())? {
                "fatal" => Some(Level::Fatal),
                "error" => Some(Level::Error),
                "warn" => Some(Level::Warn),
                "info" => Some(Level::Info),
                "debug" => Some(Level::Debug),
                "trace" => Some(Level::Trace),
                "silent" => None,
                _ => return Err(()),
            };
        }
        if let Some(v) = present(m.get("terminal")) {
            s.terminal = match v.as_str().ok_or(())? {
                "pretty" => Terminal::Pretty,
                "json" => Terminal::Json,
                _ => return Err(()),
            };
        }
        if let Some(f) = m.get("file").filter(|f| !f.is_null()) {
            let Value::Object(f) = f else { return Err(()) };
            if let Some(v) = f.get("enabled").filter(|v| !v.is_null()) {
                s.file.enabled = v.as_bool().ok_or(())?;
            }
            if let Some(v) = present(f.get("max_size_mb")) {
                s.file.max_size_mb = whole(v, 1, 1024)?;
            }
            if let Some(v) = present(f.get("max_files")) {
                s.file.max_files = whole(v, 1, 50)?;
            }
        }
        Ok(s)
    }

    /// The settings of a stored `logging` section; a missing or invalid section gives the defaults and reports nothing, leaving
    /// the report to the store (CFG-LOG-003).
    // @spec CFG-LOG-002, CFG-LOG-003, CFG-LOG-004
    pub fn from_section(section: Option<&Value>) -> Self {
        section
            .filter(|s| !s.is_null())
            .and_then(|s| Self::parse(s).ok())
            .unwrap_or_default()
    }
}

/// Where the terminal form is written; standard output unless a test swaps it.
pub trait TerminalOut: Send + Sync {
    fn write(&self, text: &str);
    fn is_tty(&self) -> bool;
}

/// Standard output, written whole before the call returns.
pub struct Stdout;

impl TerminalOut for Stdout {
    fn write(&self, text: &str) {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    }
    fn is_tty(&self) -> bool {
        // SAFETY: `isatty` only reads the descriptor's state.
        unsafe { libc::isatty(1) == 1 }
    }
}

/// Standard error, written whole before the call returns.
pub struct Stderr;

impl TerminalOut for Stderr {
    fn write(&self, text: &str) {
        use std::io::Write;
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(text.as_bytes()).and_then(|()| err.flush());
    }
    fn is_tty(&self) -> bool {
        // SAFETY: `isatty` only reads the descriptor's state.
        unsafe { libc::isatty(2) == 1 }
    }
}

/// One warning of the process's log, the sink the start installed (nothing before it is installed): how an embedding program writes its own.
pub fn warn_to_process_log(message: &str) {
    tracing::warn!("{message}");
}

pub struct SinkOptions {
    pub service: String,
    pub settings: LoggingSettings,
    pub data_dir: PathBuf,
    /// `false` builds a sink that writes no file, whatever `logging.file.enabled` holds (CFG-LOG-022).
    pub file: bool,
    pub out: Arc<dyn TerminalOut>,
    pub pid: u32,
    pub hostname: String,
    /// The time of an entry, in epoch milliseconds.
    pub clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    /// Writes a time as `HH:MM:SS.mmm`, in local time by default.
    pub local_clock: fn(i64) -> String,
    /// Whether `NO_COLOR` is set and not empty (CFG-LOG-009); read from the environment by default.
    pub no_color: bool,
}

fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is 256 bytes and `gethostname` writes at most its length.
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    if !ok {
        return String::new();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).to_string()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl SinkOptions {
    pub fn new(
        service: &str,
        settings: LoggingSettings,
        data_dir: PathBuf,
        out: Arc<dyn TerminalOut>,
    ) -> Self {
        SinkOptions {
            service: service.to_string(),
            settings,
            data_dir,
            file: true,
            out,
            pid: std::process::id(),
            hostname: hostname(),
            clock: Arc::new(now_ms),
            local_clock,
            no_color: std::env::var("NO_COLOR").is_ok_and(|v| !v.is_empty()),
        }
    }
}

/// `value` with every field named in `REDACTED_KEYS`, at any depth of its objects and arrays, replaced by `[Redacted]`; the
/// caller's value is not modified.
// @spec CFG-LOG-024
pub fn redact(value: &Value) -> Value {
    match value {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let censored = REDACTED_KEYS.contains(&k.to_lowercase().as_str());
                    (
                        k.clone(),
                        if censored {
                            Value::String(CENSOR.into())
                        } else {
                            redact(v)
                        },
                    )
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(redact).collect()),
        other => other.clone(),
    }
}

/// The process's one logging sink: both outputs written before the call returns, the level, terminal form and file settings fixed
/// when it is built (CFG-LOG-004, CFG-LOG-013, CFG-LOG-017).
pub struct Sink {
    service: String,
    settings: LoggingSettings,
    out: Arc<dyn TerminalOut>,
    pid: u32,
    hostname: String,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    local_clock: fn(i64) -> String,
    colour: bool,
    file: Mutex<Option<LogFile>>,
}

impl Sink {
    // @spec CFG-LOG-017, CFG-LOG-022
    pub fn new(o: SinkOptions) -> Arc<Sink> {
        let colour = o.out.is_tty() && !o.no_color;
        let s = &o.settings;
        let warn_to: Arc<dyn Fn(&str) + Send + Sync>;
        let (out, service, pid, hostname, clock, terminal, local) = (
            o.out.clone(),
            o.service.clone(),
            o.pid,
            o.hostname.clone(),
            o.clock.clone(),
            s.terminal.clone(),
            o.local_clock,
        );
        warn_to = Arc::new(move |msg: &str| {
            // One warning about the log file itself, to the terminal only, in the terminal's form.
            let line = render(
                &service,
                pid,
                &hostname,
                clock(),
                Level::Warn,
                &Map::new(),
                Some(msg),
            );
            write_terminal(&*out, &terminal, local, colour, &line);
        });
        let file = (o.file && s.file.enabled).then(|| {
            let warn = warn_to.clone();
            LogFile::new(
                o.data_dir.join("logs"),
                &o.service,
                s.file.max_size_mb * 1024 * 1024,
                s.file.max_files,
                Box::new(move |m| warn(m)),
            )
        });
        Arc::new(Sink {
            service: o.service,
            settings: o.settings,
            out: o.out,
            pid: o.pid,
            hostname: o.hostname,
            clock: o.clock,
            local_clock: o.local_clock,
            colour,
            file: Mutex::new(file),
        })
    }

    fn enabled(&self, level: Level) -> bool {
        self.settings.level.is_some_and(|min| level >= min)
    }

    fn write_line(&self, line: &str) {
        write_terminal(
            &*self.out,
            &self.settings.terminal,
            self.local_clock,
            self.colour,
            line,
        );
        if let Some(f) = self.file.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            f.write(line);
        }
    }

    fn entry(&self, level: Level, fields: &Map<String, Value>, msg: Option<&str>) {
        if !self.enabled(level) {
            return;
        }
        let fields = match redact(&Value::Object(fields.clone())) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let line = render(
            &self.service,
            self.pid,
            &self.hostname,
            (self.clock)(),
            level,
            &fields,
            msg,
        );
        self.write_line(&line);
    }

    /// Writes one entry to both outputs when `level` is at or above `logging.level`.
    // @spec CFG-LOG-011, CFG-LOG-012, CFG-LOG-013, CFG-LOG-024
    pub fn emit(&self, level: Level, fields: &Map<String, Value>, msg: &str) {
        self.entry(level, fields, Some(msg));
    }

    /// A `tracing` dispatcher that writes every event through this sink.
    pub fn dispatch(self: &Arc<Self>) -> Dispatch {
        Dispatch::new(self.subscriber())
    }

    /// The `tracing` subscriber of this sink, which `dispatch` wraps.
    pub fn subscriber(self: &Arc<Self>) -> SinkSubscriber {
        SinkSubscriber(self.clone())
    }

    /// Logs a panic at `fatal` with it as `err`, the Rust form of the uncaught exception of CFG-LOG-023.
    // @spec CFG-LOG-023
    pub fn log_panic(&self, message: &str, location: Option<&str>) {
        let stack = match location {
            Some(l) => format!("Panic: {message}\n    at {l}"),
            None => format!("Panic: {message}"),
        };
        let err = serde_json::json!({"type": "Panic", "message": message, "stack": stack});
        let mut fields = Map::new();
        fields.insert("err".into(), err);
        self.emit(Level::Fatal, &fields, "uncaught exception");
    }

    /// Makes this sink the process's `tracing` output and logs panics through it, and then lets the previous panic hook print as
    /// before. A later call replaces the sink the process writes through (the global default is one forwarder, and the panic hook is
    /// installed once), so the process has one sink at a time.
    pub fn install(self: &Arc<Self>) {
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.clone());
        INSTALL.call_once(|| {
            let _ = tracing::dispatcher::set_global_default(Dispatch::new(Forward));
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                let message = info
                    .payload()
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| info.payload().downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".to_string());
                let location = info
                    .location()
                    .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
                if let Some(sink) = active() {
                    sink.log_panic(&message, location.as_deref());
                }
                previous(info);
            }));
        });
    }
}

static ACTIVE: Mutex<Option<Arc<Sink>>> = Mutex::new(None);
static INSTALL: std::sync::Once = std::sync::Once::new();

fn active() -> Option<Arc<Sink>> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The dispatcher of `Log::Off`: it writes nothing. It is one process-wide dispatcher that is registered for good, never
/// `Dispatch::none()`: `tracing-core` takes the interest of a call site from the default of the thread that reaches it first while at most
/// one dispatcher is registered, and caches it, so a thread under `none` would make a call site `never` for every dispatcher that
/// registers later. This one answers `sometimes` to every call site and leaves the level hint unset, so it changes neither.
// @spec DSRV-START-020
pub fn silent_dispatch() -> Dispatch {
    static SILENT: std::sync::OnceLock<Dispatch> = std::sync::OnceLock::new();
    SILENT.get_or_init(|| Dispatch::new(Silent)).clone()
}

struct Silent;

impl Subscriber for Silent {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        false
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, _: &Event<'_>) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// The process's global default: it writes through the sink most recently installed.
struct Forward;

impl Subscriber for Forward {
    /// Asked at every event, not once per call site: the installed sink's level can change.
    fn register_callsite(&self, _: &'static Metadata<'static>) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        active().is_some_and(|s| s.enabled(Level::of(meta)))
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        if let Some(s) = active() {
            SinkSubscriber(s).event(event);
        }
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// The JSON line pino writes: the level, the time, the process, the logger's name, the entry's own fields and the message, in that
/// order, ending in a line feed.
fn render(
    service: &str,
    pid: u32,
    hostname: &str,
    time: i64,
    level: Level,
    fields: &Map<String, Value>,
    msg: Option<&str>,
) -> String {
    let mut s = String::with_capacity(160);
    s.push_str(&format!(
        "{{\"level\":{},\"time\":{time},\"pid\":{pid},\"hostname\":",
        level.number()
    ));
    json::quote(hostname, &mut s);
    s.push_str(",\"name\":");
    json::quote(service, &mut s);
    for (k, v) in fields {
        s.push(',');
        json::quote(k, &mut s);
        s.push(':');
        json::write(v, None, &mut s);
    }
    if let Some(m) = msg {
        s.push_str(",\"msg\":");
        json::quote(m, &mut s);
    }
    s.push_str("}\n");
    s
}

/// The terminal text of one serialised entry: the line itself for `json`, the laid-out lines for `pretty`.
fn write_terminal(
    out: &dyn TerminalOut,
    terminal: &Terminal,
    local: fn(i64) -> String,
    colour: bool,
    line: &str,
) {
    match terminal {
        Terminal::Json => out.write(line),
        Terminal::Pretty => out.write(&format_pretty(line, colour, &local)),
    }
}

/// Collects an event's fields in the order its callsite names them.
#[derive(Default)]
struct Fields {
    map: Map<String, Value>,
    message: Option<String>,
}

impl Fields {
    fn put(&mut self, f: &Field, v: Value) {
        self.map.insert(f.name().to_string(), v);
    }
}

impl Visit for Fields {
    fn record_str(&mut self, f: &Field, v: &str) {
        if f.name() == "message" {
            self.message = Some(v.to_string());
        } else {
            self.put(f, Value::String(v.to_string()));
        }
    }
    fn record_i64(&mut self, f: &Field, v: i64) {
        self.put(f, v.into());
    }
    fn record_u64(&mut self, f: &Field, v: u64) {
        self.put(f, v.into());
    }
    fn record_bool(&mut self, f: &Field, v: bool) {
        self.put(f, v.into());
    }
    fn record_f64(&mut self, f: &Field, v: f64) {
        self.put(
            f,
            serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number),
        );
    }
    fn record_debug(&mut self, f: &Field, v: &dyn std::fmt::Debug) {
        if f.name() == "message" {
            self.message = Some(format!("{v:?}"));
        } else {
            self.put(f, Value::String(format!("{v:?}")));
        }
    }
}

/// Writes every event through its sink; see `Sink::subscriber`.
pub struct SinkSubscriber(Arc<Sink>);

// @spec DSRV-START-021
impl Subscriber for SinkSubscriber {
    /// Never `never` or `always`: another dispatcher may reach the call site later, and the answer is asked at each event.
    fn register_callsite(&self, _: &'static Metadata<'static>) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        self.0.enabled(Level::of(meta))
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut f = Fields::default();
        event.record(&mut f);
        self.0
            .entry(Level::of(event.metadata()), &f.map, f.message.as_deref());
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}
