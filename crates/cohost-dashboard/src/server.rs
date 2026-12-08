//! The library's entry point (DSRV-LAY-002): starts the server from parsed options and returns a handle that reports the bound
//! addresses and the number of LAN pages, and stops it.
use crate::access::{Gate, UnlockLinks, unlock_base, unlock_line, unlock_url};
use crate::args::DashboardFlags;
use crate::files::{locate_docs_dir, locate_ui_dir};
use crate::listeners::{ListenError, ListenerOptions, Listeners, Timeouts, start_listeners};
use crate::logging::{LoggingSettings, Sink, SinkOptions, Stdout, TerminalOut};
use crate::opener::platform_open;
use crate::routes::{self, App};
use cohost_store::store::{Profile, Store, StoreOptions};
use serde_json::Value;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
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

/// Logs one warning of the server's own log (the opener's failure, DASH-SHELL-UNL-015).
pub type Warn = Arc<dyn Fn(&str) + Send + Sync>;

/// Opens a URL in the owner's browser, once, logging its failure through `Warn` (DASH-SHELL-UNL-014).
pub type Open = Arc<dyn Fn(&str, Warn) + Send + Sync>;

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
    /// The directory of the built UI; `services/dashboard/dist-ui` under the workspace root when absent (DASH-SRV-BUILD-001).
    pub ui_dir: Option<PathBuf>,
    /// The directory of the built docs site; `docs/.vitepress/dist` under the workspace root when absent (DASH-SRV-DOCS-001).
    pub docs_dir: Option<PathBuf>,
    /// Where the unlock line is written (DASH-SHELL-UNL-001): standard output, never the log.
    pub out: Arc<dyn TerminalOut>,
    /// Opens the first unlock link in a browser (DSRV-LAY-002). Only the binary sets it, from `--open`; the app has a window and
    /// leaves it unset.
    pub open: Option<Open>,
}

impl Options {
    /// The options of the binary: the process's data directory, the process's log and the Node server's timers.
    pub fn headless(flags: DashboardFlags) -> Self {
        Options {
            data_dir: None,
            key_file: None,
            lan_host: None,
            timeouts: Timeouts::default(),
            log: Log::Process,
            ui_dir: None,
            docs_dir: None,
            out: Arc::new(Stdout),
            open: flags.open.then(platform_open),
            flags,
        }
    }
}

#[derive(Debug)]
pub enum StartError {
    /// The settings store could not be opened or read.
    Settings(String),
    /// A listener could not bind (DASH-HOST-003).
    Listen(ListenError),
    /// The operating system's random source failed, so no unlock link could be made.
    Random(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Settings(m) => write!(f, "cannot read the settings store: {m}"),
            StartError::Listen(e) => e.fmt(f),
            StartError::Random(m) => write!(f, "cannot make an unlock link: {m}"),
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
    cohost_name: String,
    port: u16,
    lan_port: u16,
    allowed_hosts: Vec<String>,
    logging: Option<Value>,
}

fn read_settings(
    data_dir: PathBuf,
    key_file: Option<PathBuf>,
) -> Result<(Settings, Store), StartError> {
    let settings_err = |m: String| StartError::Settings(m);
    let mut o = StoreOptions::new(&data_dir);
    o.key_file = key_file;
    o.profile = Profile::Dashboard;
    let store = Store::open(&o).map_err(|e| settings_err(e.message))?;
    let cfg = store.config().map_err(|e| settings_err(e.message))?;
    let dash = &cfg["dashboard"];
    let port = |k: &str| dash[k].as_u64().and_then(|p| u16::try_from(p).ok());
    let settings = Settings {
        cohost_name: cfg["cohost"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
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
    };
    Ok((settings, store))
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
    let (settings, store) = tokio::task::spawn_blocking(move || read_settings(dir, key_file))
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
    let cwd = std::env::current_dir().map_err(|e| StartError::Settings(e.to_string()))?;
    let app = Arc::new(App {
        gate: Gate::new(Arc::new(Mutex::new(store))),
        links: UnlockLinks::new(),
        ui_dir: options.ui_dir.unwrap_or_else(|| locate_ui_dir(&cwd)),
        docs_dir: options.docs_dir.unwrap_or_else(|| locate_docs_dir(&cwd)),
        cohost_name: settings.cohost_name,
    });
    let bind = options
        .flags
        .host
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let listeners = start_listeners(ListenerOptions {
        router: routes::router(app.clone()),
        bind: bind.clone(),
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
    // The first unlock line of the process, on standard output alone and never through the log (DASH-SHELL-UNL-001).
    let base = unlock_base(&bind, listeners.full_addr.port());
    app.links.set_base(base.clone());
    let nonce = match app.links.issue() {
        Ok(n) => n,
        Err(e) => {
            listeners.stop().await;
            return Err(StartError::Random(e.to_string()));
        }
    };
    options
        .out
        .write(&format!("{}\n", unlock_line(&base, &nonce)));
    if let Some(open) = options.open {
        let warn_dispatch = dispatch.clone();
        let warn: Warn = Arc::new(move |m: &str| {
            tracing::dispatcher::with_default(&warn_dispatch, || tracing::warn!("{m}"));
        });
        open(&unlock_url(&base, &nonce), warn);
    }
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::info!(
            "the dashboard is locked: open the unlock link printed in this terminal, or paste the control token from your password manager when the page asks"
        );
    });
    Ok(Handle { listeners })
}
