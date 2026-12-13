//! A scripted runner of host helpers (DSRV-HLP-001): it records what it is asked to start and hands back a process that exists only
//! as channels, which the test feeds lines and ends. Nothing here starts a program.
use cohost_dashboard::helpers::{
    HelperCommand, HelperExit, HelperProcess, HelperRunner, HelperSignal,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

/// What one start was given.
#[derive(Clone, Debug)]
pub struct Seen {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub stdin: Vec<u8>,
}

struct Proc {
    lines: Option<mpsc::Sender<String>>,
    exit: Option<oneshot::Sender<HelperExit>>,
}

#[derive(Default)]
pub struct FakeRunner {
    pub seen: Mutex<Vec<Seen>>,
    /// The reason every start fails with, when set.
    pub fail: Mutex<Option<String>>,
    /// Whether the process ignores SIGTERM, so only SIGKILL ends it.
    pub ignore_term: AtomicBool,
    pub signals: Mutex<Vec<HelperSignal>>,
    proc: Arc<Mutex<Option<Proc>>>,
    pids: AtomicU32,
}

impl FakeRunner {
    pub fn new() -> Arc<FakeRunner> {
        Arc::new(FakeRunner {
            pids: AtomicU32::new(4000),
            ..FakeRunner::default()
        })
    }

    pub fn starts(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    pub fn last(&self) -> Seen {
        self.seen.lock().unwrap().last().cloned().expect("a start")
    }

    /// The process writes a line.
    pub async fn line(&self, text: &str) {
        let tx = self
            .proc
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|p| p.lines.clone())
            .expect("a running process");
        tx.send(text.to_string()).await.unwrap();
    }

    /// The process ends by itself.
    pub fn exit(&self, exit: HelperExit) {
        end(&self.proc, exit);
    }

    pub fn signalled(&self) -> Vec<HelperSignal> {
        self.signals.lock().unwrap().clone()
    }
}

fn end(proc: &Mutex<Option<Proc>>, exit: HelperExit) {
    if let Some(mut p) = proc.lock().unwrap().take() {
        p.lines.take();
        if let Some(tx) = p.exit.take() {
            let _ = tx.send(exit);
        }
    }
}

/// The runner as the server takes it; the test keeps the `FakeRunner` to script it.
pub struct Runner(pub Arc<FakeRunner>);

impl HelperRunner for Runner {
    fn start(&self, command: HelperCommand) -> Result<HelperProcess, String> {
        let me = &self.0;
        me.seen.lock().unwrap().push(Seen {
            program: command.program.clone(),
            args: command.args.clone(),
            cwd: command.cwd.clone(),
            stdin: command.stdin.expose().to_vec(),
        });
        if let Some(why) = me.fail.lock().unwrap().clone() {
            return Err(why);
        }
        let (line_tx, lines) = mpsc::channel(64);
        let (exit_tx, exit) = oneshot::channel();
        *me.proc.lock().unwrap() = Some(Proc {
            lines: Some(line_tx),
            exit: Some(exit_tx),
        });
        let (proc, runner) = (me.proc.clone(), me.clone());
        let signal = Arc::new(move |s: HelperSignal| {
            runner.signals.lock().unwrap().push(s);
            match s {
                HelperSignal::Term if runner.ignore_term.load(Ordering::SeqCst) => {}
                HelperSignal::Term => end(
                    &proc,
                    HelperExit {
                        code: Some(0),
                        signal: None,
                    },
                ),
                HelperSignal::Kill => end(
                    &proc,
                    HelperExit {
                        code: None,
                        signal: Some("SIGKILL".into()),
                    },
                ),
            }
        });
        Ok(HelperProcess {
            pid: me.pids.fetch_add(1, Ordering::SeqCst) + 1,
            lines,
            exit,
            signal,
        })
    }
}
