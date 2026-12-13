//! A fake implementation of the window trait (DESK-LAY-007): no display and no Tauri crate. It records every operation in order on a
//! channel, answers as it is told, redeems an unlock link the way a webview does (by requesting it from the server), and lets a test play
//! the window's events (a close, a navigation, a new-window request, the end).
#![allow(dead_code)]
use cohost_desktop::lifecycle::DialogAnswer;
use cohost_desktop::shell::{CloseDialog, Window, WindowError, WindowEvents, WindowFactory};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Made,
    /// `open(first_url)` was called.
    Open(String),
    Load(String),
    Raise,
    Dialog(CloseDialog),
    /// The dialog returned this answer.
    DialogAnswered(DialogAnswer),
    Close,
}

pub struct Behavior {
    /// The factory fails with this cause.
    pub factory_fails: Option<String>,
    /// `open` fails with this cause.
    pub open_fails: Option<String>,
    /// The failure of `open` quotes the first URL.
    pub echo_url: bool,
    /// A load of an unlock link requests it from the server, as a webview does; false leaves it unredeemed.
    pub redeem: bool,
    /// Every `load` fails with this cause.
    pub load_fails: Option<String>,
    /// The window ends (`on_ended`) inside `open`, before it returns.
    pub end_in_open: bool,
    /// `open` waits for `release` before it loads anything.
    pub gate: bool,
    /// A `load` waits for `release_load` after it recorded `Load`.
    pub load_gate: bool,
    /// The factory waits for `release_factory` after it recorded `Made`.
    pub factory_gate: bool,
}

impl Default for Behavior {
    fn default() -> Self {
        Behavior {
            factory_fails: None,
            open_fails: None,
            echo_url: false,
            redeem: true,
            load_fails: None,
            end_in_open: false,
            gate: false,
            factory_gate: false,
            load_gate: false,
        }
    }
}

struct Inner {
    behavior: Mutex<Behavior>,
    ops: UnboundedSender<Op>,
    log: Mutex<Vec<Op>>,
    events: Mutex<Option<Arc<dyn WindowEvents>>>,
    /// The dialog's answers, in order; with none left the dialog waits for `answer_dialog`.
    scripted: Mutex<VecDeque<DialogAnswer>>,
    answers_tx: Mutex<Sender<DialogAnswer>>,
    answers_rx: Mutex<Receiver<DialogAnswer>>,
    release_tx: Mutex<Sender<()>>,
    release_rx: Mutex<Receiver<()>>,
    load_tx: Mutex<Sender<()>>,
    load_rx: Mutex<Receiver<()>>,
    factory_tx: Mutex<Sender<()>>,
    factory_rx: Mutex<Receiver<()>>,
    /// A dialog is showing and waits for an answer.
    dialog_open: std::sync::atomic::AtomicBool,
    /// The webview directory each call of the factory was handed.
    webview_dirs: Mutex<Vec<std::path::PathBuf>>,
    owner: Mutex<Option<String>>,
    /// `on_ended` was called by `close`.
    ended: std::sync::atomic::AtomicBool,
}

/// The window the factory hands out, one per `FakeWindow`.
#[derive(Clone)]
pub struct FakeWindow(Arc<Inner>);

pub fn fake_window() -> (FakeWindow, UnboundedReceiver<Op>) {
    let (ops, rx) = unbounded_channel();
    let (answers_tx, answers_rx) = channel();
    let (release_tx, release_rx) = channel();
    let (factory_tx, factory_rx) = channel();
    let (load_tx, load_rx) = channel();
    (
        FakeWindow(Arc::new(Inner {
            behavior: Mutex::new(Behavior::default()),
            ops,
            log: Mutex::new(Vec::new()),
            events: Mutex::new(None),
            scripted: Mutex::new(VecDeque::new()),
            answers_tx: Mutex::new(answers_tx),
            answers_rx: Mutex::new(answers_rx),
            release_tx: Mutex::new(release_tx),
            release_rx: Mutex::new(release_rx),
            load_tx: Mutex::new(load_tx),
            load_rx: Mutex::new(load_rx),
            factory_tx: Mutex::new(factory_tx),
            factory_rx: Mutex::new(factory_rx),
            dialog_open: std::sync::atomic::AtomicBool::new(false),
            webview_dirs: Mutex::new(Vec::new()),
            owner: Mutex::new(None),
            ended: std::sync::atomic::AtomicBool::new(false),
        })),
        rx,
    )
}

/// What a webview does with an unlock link: requests it from the server, which records the redemption. The owner cookie the answer
/// sets, as a `Cookie` header value, is what the webview would keep.
fn request(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("http://")
        .filter(|_| url.contains("/unlock?n="))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if let Ok(mut s) = std::net::TcpStream::connect(host) {
        let _ = write!(
            s,
            "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        );
        let mut sink = Vec::new();
        let _ = s.read_to_end(&mut sink);
        let head = String::from_utf8_lossy(&sink).into_owned();
        return head.lines().find_map(|l| {
            let (name, value) = l.split_once(':')?;
            let value = value.trim().split(';').next()?;
            (name.eq_ignore_ascii_case("set-cookie") && value.starts_with("cohost_owner="))
                .then(|| value.to_string())
        });
    }
    None
}

impl FakeWindow {
    pub fn set(&self, f: impl FnOnce(&mut Behavior)) {
        f(&mut self.0.behavior.lock().unwrap());
    }

    /// The factory of the window: records `Made` and hands out this window, or fails.
    pub fn factory(&self) -> WindowFactory {
        let me = self.clone();
        Arc::new(move |dir: &std::path::Path| {
            me.0.webview_dirs.lock().unwrap().push(dir.to_path_buf());
            me.record(Op::Made);
            if me.0.behavior.lock().unwrap().factory_gate {
                let _ =
                    me.0.factory_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(30));
            }
            match me.0.behavior.lock().unwrap().factory_fails.clone() {
                Some(cause) => Err(WindowError(cause)),
                None => Ok(Arc::new(me.clone()) as Arc<dyn Window>),
            }
        })
    }

    /// The webview directory each call of the factory was handed, in order.
    pub fn webview_dirs(&self) -> Vec<std::path::PathBuf> {
        self.0.webview_dirs.lock().unwrap().clone()
    }

    fn record(&self, op: Op) {
        self.0.log.lock().unwrap().push(op.clone());
        let _ = self.0.ops.send(op);
    }

    /// Every operation so far, in order.
    pub fn ops(&self) -> Vec<Op> {
        self.0.log.lock().unwrap().clone()
    }

    /// The answers the dialog gives, one for each time it is shown.
    pub fn script_dialog(&self, answers: &[DialogAnswer]) {
        self.0
            .scripted
            .lock()
            .unwrap()
            .extend(answers.iter().copied());
    }

    /// Answers a dialog that is waiting.
    pub fn answer_dialog(&self, a: DialogAnswer) {
        let _ = self.0.answers_tx.lock().unwrap().send(a);
    }

    /// Lets an `open` that is held at the gate go on.
    pub fn release(&self) {
        let _ = self.0.release_tx.lock().unwrap().send(());
    }

    /// Lets a `load` that is held at its gate go on.
    pub fn release_load(&self) {
        let _ = self.0.load_tx.lock().unwrap().send(());
    }

    /// Lets a factory that is held at its gate go on.
    pub fn release_factory(&self) {
        let _ = self.0.factory_tx.lock().unwrap().send(());
    }

    /// The events the library handed over with `open`, to play the window's side.
    pub fn events(&self) -> Arc<dyn WindowEvents> {
        self.0
            .events
            .lock()
            .unwrap()
            .clone()
            .expect("the window was opened")
    }

    /// The owner cookie the server last gave the window for an app link, as a `Cookie` header value.
    pub fn owner_cookie(&self) -> Option<String> {
        self.0.owner.lock().unwrap().clone()
    }

    pub fn is_open(&self) -> bool {
        self.0.events.lock().unwrap().is_some()
    }
}

impl Window for FakeWindow {
    fn open(&self, first_url: &str, events: Arc<dyn WindowEvents>) -> Result<(), WindowError> {
        *self.0.events.lock().unwrap() = Some(events.clone());
        // The behaviour is read before the operation is published: a test that changes it once it saw `Open` changes the loads after it,
        // never this open.
        let (gate, fails, echo, redeem, end) = {
            let b = self.0.behavior.lock().unwrap();
            (
                b.gate,
                b.open_fails.clone(),
                b.echo_url,
                b.redeem,
                b.end_in_open,
            )
        };
        self.record(Op::Open(first_url.to_string()));
        if gate {
            let _ = self
                .0
                .release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(30));
        }
        if let Some(cause) = fails {
            return Err(WindowError(if echo {
                format!("{cause} (the url was {first_url})")
            } else {
                cause
            }));
        }
        if redeem && let Some(owner) = request(first_url) {
            *self.0.owner.lock().unwrap() = Some(owner);
        }
        if end {
            events.on_ended();
        }
        Ok(())
    }

    fn load(&self, address: &str) -> Result<(), WindowError> {
        let (fails, redeem, gate) = {
            let b = self.0.behavior.lock().unwrap();
            (b.load_fails.clone(), b.redeem, b.load_gate)
        };
        self.record(Op::Load(address.to_string()));
        if gate {
            let _ = self
                .0
                .load_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(30));
        }
        if let Some(c) = fails {
            return Err(WindowError(c));
        }
        if redeem && let Some(owner) = request(address) {
            *self.0.owner.lock().unwrap() = Some(owner);
        }
        Ok(())
    }

    fn raise(&self) {
        self.record(Op::Raise);
    }

    fn show_close_dialog(&self, dialog: &CloseDialog) -> DialogAnswer {
        // The dialog counts as open before it is published: a `close` that lands once a test saw `Dialog` must end it.
        self.0.dialog_open.store(true, Ordering::SeqCst);
        self.record(Op::Dialog(dialog.clone()));
        let scripted = self.0.scripted.lock().unwrap().pop_front();
        let answer = match scripted {
            Some(a) => a,
            None => self
                .0
                .answers_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or(DialogAnswer::Closed),
        };
        self.0.dialog_open.store(false, Ordering::SeqCst);
        self.record(Op::DialogAnswered(answer));
        answer
    }

    /// Ends a dialog that is open, which then returns `Closed`, and ends the window: `on_ended` follows, once (the contract of
    /// `Window::close`).
    fn close(&self) {
        self.record(Op::Close);
        if self.0.dialog_open.load(Ordering::SeqCst) {
            let _ = self.0.answers_tx.lock().unwrap().send(DialogAnswer::Closed);
        }
        let events = self.0.events.lock().unwrap().clone();
        if let Some(events) = events
            && !self.0.ended.swap(true, Ordering::SeqCst)
        {
            events.on_ended();
        }
    }
}

/// Waits (bounded) for the next operation that satisfies `want`, skipping the others.
pub async fn next_op(rx: &mut UnboundedReceiver<Op>, want: impl Fn(&Op) -> bool) -> Op {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let op = rx.recv().await.expect("the window's channel is open");
            if want(&op) {
                return op;
            }
        }
    })
    .await
    .expect("the operation happened within 30 s")
}
