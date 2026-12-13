//! The app's whole life under test: `run` over a named temporary site, a fake window, a fake opener, captured standard streams and log, and
//! a shutdown the test fires. Everything outside the process is injected; nothing here raises a real signal or starts a real program.
#![allow(dead_code)]
use super::fake_window::{FakeWindow, Op, fake_window};
use super::{Site, TOKEN};
use cohost_dashboard::Log;
use cohost_dashboard::embed::Signal;
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::locations::Given;
use cohost_dashboard::logging::TerminalOut;
use cohost_dashboard::start::{Shutdown, ShutdownTrigger};
use cohost_desktop::opener::Opener;
use cohost_desktop::run::{Deps, run};
use cohost_desktop::shell::WindowFactory;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Default)]
pub struct Capture {
    text: Mutex<String>,
    changed: Notify,
}

impl TerminalOut for Capture {
    fn write(&self, text: &str) {
        self.text.lock().unwrap().push_str(text);
        self.changed.notify_waiters();
    }
    fn is_tty(&self) -> bool {
        false
    }
}

impl Capture {
    pub fn text(&self) -> String {
        self.text.lock().unwrap().clone()
    }

    /// Waits (bounded) until the text satisfies `want`.
    pub async fn until(&self, want: impl Fn(&str) -> bool) -> String {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let n = self.changed.notified();
                tokio::pin!(n);
                n.as_mut().enable();
                if want(&self.text()) {
                    return self.text();
                }
                n.await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out; the text was: {}", self.text()))
    }
}

/// The opener double: which programs exist, whether starting one fails, and every start as `(program, address)`.
pub struct FakeOpener {
    pub programs: Vec<&'static str>,
    pub fails: bool,
    pub spawned: Mutex<Vec<(String, String)>>,
    pub changed: Notify,
}

impl FakeOpener {
    pub fn with(programs: &[&'static str], fails: bool) -> Arc<FakeOpener> {
        Arc::new(FakeOpener {
            programs: programs.to_vec(),
            fails,
            spawned: Mutex::default(),
            changed: Notify::new(),
        })
    }

    pub fn spawned(&self) -> Vec<(String, String)> {
        self.spawned.lock().unwrap().clone()
    }

    pub async fn until_spawned(&self, n: usize) -> Vec<(String, String)> {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let c = self.changed.notified();
                tokio::pin!(c);
                c.as_mut().enable();
                if self.spawned().len() >= n {
                    return self.spawned();
                }
                c.await;
            }
        })
        .await
        .expect("the opener was started")
    }
}

impl Opener for FakeOpener {
    fn exists(&self, program: &str) -> bool {
        self.programs.contains(&program)
    }
    fn spawn(&self, program: &str, address: &str) -> std::io::Result<()> {
        self.spawned
            .lock()
            .unwrap()
            .push((program.to_string(), address.to_string()));
        self.changed.notify_waiters();
        if self.fails {
            Err(std::io::Error::other("the program would not start"))
        } else {
            Ok(())
        }
    }
}

/// One run of the app.
pub struct Rig {
    pub given: Given,
    pub port: u16,
    pub lan_port: u16,
    pub data: std::path::PathBuf,
    pub window: FakeWindow,
    pub ops: UnboundedReceiver<Op>,
    pub opener: Arc<FakeOpener>,
    pub stdout: Arc<Capture>,
    pub stderr: Arc<Capture>,
    pub log: Arc<Mutex<Vec<String>>>,
    pub trigger: ShutdownTrigger,
    pub task: Option<tokio::task::JoinHandle<i32>>,
    deps: Option<Deps>,
    /// Keeps the temporary directory.
    pub dir: tempfile::TempDir,
}

/// What a test may change before the run starts.
pub struct Setup {
    pub factory: Option<WindowFactory>,
    pub env: BTreeMap<String, String>,
    pub given: Option<Given>,
    pub feed: Option<FeedConfig>,
    pub stack: Option<cohost_dashboard::start::StackFactory>,
    pub probe_limit: Duration,
    pub default_port: Option<u16>,
    pub stop_limit: Duration,
    pub opener: Arc<FakeOpener>,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            factory: None,
            env: BTreeMap::new(),
            given: None,
            feed: None,
            stack: None,
            probe_limit: Duration::from_secs(2),
            default_port: None,
            stop_limit: Duration::from_secs(10),
            opener: FakeOpener::with(&["xdg-open"], false),
        }
    }
}

impl Rig {
    pub fn new(invalid_settings: bool) -> Rig {
        Rig::with(invalid_settings, |_| {})
    }

    pub fn with(invalid_settings: bool, setup: impl FnOnce(&mut Setup)) -> Rig {
        let site: Site = super::site(invalid_settings);
        let (window, ops) = fake_window();
        let mut s = Setup::default();
        setup(&mut s);
        let given = s.given.clone().unwrap_or_else(|| site.given());
        let (shutdown, trigger) = Shutdown::manual();
        let (stdout, stderr) = (Arc::new(Capture::default()), Arc::new(Capture::default()));
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        let deps = Deps {
            given: given.clone(),
            env: Some(s.env.clone()),
            lan_host: Some("127.0.0.1".into()),
            log: Log::Off,
            feed: s.feed.take().unwrap_or(FeedConfig {
                redis_url: Some("redis://127.0.0.1:1".into()),
                ..FeedConfig::default()
            }),
            stack: s.stack.take(),
            helpers: None,
            window: s.factory.clone().unwrap_or_else(|| window.factory()),
            opener: s.opener.clone(),
            stdout: stdout.clone(),
            stderr: stderr.clone(),
            log_warn: {
                let log = log.clone();
                Arc::new(move |m: &str| log.lock().unwrap().push(m.to_string()))
            },
            shutdown: (shutdown, trigger.clone()),
            probe_limit: s.probe_limit,
            default_port: s.default_port.unwrap_or_else(super::free_port),
            stop_limit: s.stop_limit,
        };
        Rig {
            port: site.port,
            lan_port: site.lan_port,
            data: site.data.clone(),
            given,
            window,
            ops,
            opener: s.opener,
            stdout,
            stderr,
            log,
            trigger,
            task: None,
            deps: Some(deps),
            dir: site.dir,
        }
    }

    /// Names the stack factory of a run that has not started.
    pub fn set_stack(&mut self, factory: cohost_dashboard::start::StackFactory) {
        self.deps.as_mut().expect("not started").stack = Some(factory);
    }

    /// Starts the app with `args`.
    pub fn start(&mut self, args: &[&str]) {
        let deps = self.deps.take().expect("started once");
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        self.task = Some(tokio::spawn(async move { run(&args, deps).await }));
    }

    /// Waits for the run to end and answers its exit status.
    pub async fn finish(&mut self) -> i32 {
        let task = self.task.take().expect("started");
        tokio::time::timeout(Duration::from_secs(60), task)
            .await
            .expect("the run ended within 60 s")
            .expect("the run did not panic")
    }

    /// Everything the app wrote to standard output, standard error and the log.
    pub fn everything(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.stdout.text(),
            self.stderr.text(),
            self.log.lock().unwrap().join("\n")
        )
    }

    pub fn log_lines(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// Fires the stop a signal makes.
    pub fn signal(&self, s: Signal) {
        self.trigger.fire_signal(s);
    }
}

pub const CONTROL: &str = TOKEN;

impl Rig {
    /// Waits until the window was asked to open and answers the first URL it was given (the unlock link, or the page's address).
    pub async fn shown(&mut self) -> String {
        match super::fake_window::next_op(&mut self.ops, |o| matches!(o, Op::Open(_))).await {
            Op::Open(a) => a,
            _ => unreachable!(),
        }
    }

    /// Waits until the server has answered an app link the window requested, and answers the owner cookie it gave (a `Cookie`
    /// header value): the link is redeemed by then.
    pub async fn owner(&self) -> String {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Some(c) = self.window.owner_cookie() {
                    return c;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the window's app link was answered with the owner cookie")
    }

    /// Waits for the next `Load` the window is given and answers its URL.
    pub async fn loaded(&mut self) -> String {
        match super::fake_window::next_op(&mut self.ops, |o| matches!(o, Op::Load(_))).await {
            Op::Load(a) => a,
            _ => unreachable!(),
        }
    }

    /// The nonce file of this site.
    pub fn nonce_file(&self) -> std::path::PathBuf {
        cohost_desktop::nonce::nonce_path(&self.data)
    }

    /// The link the window consumed, from the window's record.
    pub fn consumed_link(&self) -> Option<String> {
        self.window.ops().into_iter().find_map(|o| match o {
            Op::Open(l) if l.contains("/unlock?n=") => Some(l),
            _ => None,
        })
    }

    /// Closes the window as a user does when no LAN page is connected, and answers the exit status.
    pub async fn close_and_finish(&mut self) -> i32 {
        let events = self.window.events();
        let answer = events.on_close_requested();
        assert_eq!(answer, cohost_desktop::shell::CloseAnswer::Allow);
        self.finish().await
    }

    /// Stops a run that has no window (or whose window is not used) the way a window close does, and answers the exit status.
    pub async fn stop_and_finish(&mut self) -> i32 {
        self.trigger.fire();
        self.finish().await
    }
}
