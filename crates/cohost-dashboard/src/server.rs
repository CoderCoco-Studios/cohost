//! The library's entry point (DSRV-LAY-002): starts the server from parsed options and returns a handle that reports the bound
//! addresses and the number of LAN pages, and stops it.
use crate::args::DashboardFlags;
use crate::listeners::{ListenError, ListenerOptions, Listeners, Timeouts, start_listeners};
use crate::logging::{LoggingSettings, Sink, SinkOptions, Stdout};
use crate::routes;
use cohost_store::store::{Profile, Store, StoreOptions};
use serde_json::Value;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

/// Where the server's log entries go.
pub enum Log {
    /// The process's logging sink: standard output and `<data dir>/logs/dashboard.log` (DSRV-PROC-001), installed as the
    /// process's `tracing` output.
    Process,
    /// Another `tracing` dispatcher, for a test or an embedding program.
    Dispatch(Dispatch),
    Off,
}

pub struct Options {
    /// The parsed arguments (DASH-SRV-CTRL-012).
    pub flags: DashboardFlags,
    /// The data directory the settings store lives in; the process's (`COHOST_DATA_DIR` in the test environment) when absent.
    pub data_dir: Option<PathBuf>,
    /// The store's master key file; the default of STORE-KEY-001 when absent.
    pub key_file: Option<PathBuf>,
    /// The LAN listener's address; all interfaces when absent.
    pub lan_host: Option<String>,
    pub timeouts: Timeouts,
    pub log: Log,
}

impl Options {
    /// The options of the binary: the process's data directory, the process's log and the Node server's timers.
    pub fn headless(flags: DashboardFlags) -> Self {
        Options {
            flags,
            data_dir: None,
            key_file: None,
            lan_host: None,
            timeouts: Timeouts::default(),
            log: Log::Process,
        }
    }
}

#[derive(Debug)]
pub enum StartError {
    /// The settings store could not be opened or read.
    Settings(String),
    /// A listener could not bind (DASH-HOST-003).
    Listen(ListenError),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Settings(m) => write!(f, "cannot read the settings store: {m}"),
            StartError::Listen(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for StartError {}

pub struct Handle {
    listeners: Listeners,
}

impl Handle {
    pub fn full_addr(&self) -> SocketAddr {
        self.listeners.full_addr
    }

    pub fn lan_addr(&self) -> SocketAddr {
        self.listeners.lan_addr
    }

    /// The number of LAN pages: open `/ws` and `/avatar/ws` sockets that came through the LAN listener.
    pub fn lan_pages(&self) -> usize {
        self.listeners.lan_pages.count()
    }

    pub async fn stop(self) {
        self.listeners.stop().await;
    }
}

/// The configuration the server needs at start.
struct Settings {
    port: u16,
    lan_port: u16,
    allowed_hosts: Vec<String>,
    logging: Option<Value>,
}

fn read_settings(data_dir: PathBuf, key_file: Option<PathBuf>) -> Result<Settings, StartError> {
    let settings_err = |m: String| StartError::Settings(m);
    let mut o = StoreOptions::new(&data_dir);
    o.key_file = key_file;
    o.profile = Profile::Dashboard;
    let store = Store::open(&o).map_err(|e| settings_err(e.message))?;
    let cfg = store.config().map_err(|e| settings_err(e.message))?;
    let dash = &cfg["dashboard"];
    let port = |k: &str| dash[k].as_u64().and_then(|p| u16::try_from(p).ok());
    Ok(Settings {
        port: port("port").ok_or_else(|| settings_err("dashboard.port is not a port".into()))?,
        lan_port: port("lan_port")
            .ok_or_else(|| settings_err("dashboard.lan_port is not a port".into()))?,
        allowed_hosts: dash["allowed_hosts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|h| h.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        logging: cfg.get("logging").cloned(),
    })
}

/// Starts the server: reads the settings, builds the logging sink, binds both listeners and logs where it listens.
// @spec DSRV-LAY-002, DASH-SRV-HTTP-009, DASH-HOST-001, DASH-HOST-003, DASH-HOST-006, DSRV-PROC-001
pub async fn start(options: Options) -> Result<Handle, StartError> {
    let data_dir = match options.data_dir {
        Some(d) => d,
        None => cohost_config::paths::data_dir().map_err(|e| StartError::Settings(e.message))?,
    };
    let key_file = options.key_file;
    let dir = data_dir.clone();
    let settings = tokio::task::spawn_blocking(move || read_settings(dir, key_file))
        .await
        .map_err(|e| StartError::Settings(e.to_string()))??;
    let dispatch = match options.log {
        Log::Dispatch(d) => d,
        Log::Off => Dispatch::none(),
        Log::Process => {
            let sink = Sink::new(SinkOptions::new(
                "dashboard",
                LoggingSettings::from_section(settings.logging.as_ref()),
                data_dir,
                Arc::new(Stdout),
            ));
            sink.install();
            sink.dispatch()
        }
    };
    let listeners = start_listeners(ListenerOptions {
        router: routes::router(),
        bind: options
            .flags
            .host
            .unwrap_or_else(|| "127.0.0.1".to_string()),
        port: settings.port,
        lan_port: settings.lan_port,
        lan_host: options.lan_host,
        allowed_hosts: settings.allowed_hosts,
        timeouts: options.timeouts,
    })
    .with_subscriber(dispatch.clone())
    .await
    .map_err(StartError::Listen)?;
    let ip = listeners.full_addr.ip();
    let host = if ip.is_ipv6() {
        format!("[{ip}]")
    } else {
        ip.to_string()
    };
    let url = format!("http://{host}:{}", listeners.full_addr.port());
    let lan_port = listeners.lan_addr.port();
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::info!(
            url = %url,
            lanPort = u64::from(lan_port),
            "dashboard online: {url} (full surface), LAN listener (sink) on port {lan_port}"
        );
    });
    Ok(Handle { listeners })
}
