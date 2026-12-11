//! The window layer (DESK-LAY-006): Tauri behind the window trait. It creates the window, forwards the window's events to the `WindowEvents` it
//! is handed and applies the library's answers. It holds no branch of its own on a rule of the desktop-app specs: every address goes to
//! `on_navigation` or `on_new_window`, a close request goes to `on_close_requested`, and the dialog's text and what its answer means come from
//! the library (`CloseDialog`, `DialogAnswer::of_confirmed`). Compiled only with the cargo feature `window`, in the container build.
//!
//! # Threads (the contract of `shell`)
//!
//! The toolkit's event loop owns the process's main thread, because GTK requires it. `run_with_window_layer` is called from `main` on that
//! thread: it starts the toolkit, runs the app's `work` (the tokio runtime and `run`) on a thread of its own, runs the event loop until `work`
//! returns, and returns `work`'s status. The `Window` methods are called from the runtime's blocking pool: `open` and `load` post their work
//! to the loop and wait for the page, `show_close_dialog` waits for the answer, `raise` and `close` post and return. The toolkit's callbacks
//! run on the loop's thread and return at once. No method waits on the loop from the loop. The close dialog is a GTK dialog that lives on the
//! loop's thread alone (a thread-local), reached through `run_on_main_thread`, so `close` and the window's end can dismiss it.
//!
//! # Loads
//!
//! A load is settled only by its own page load. `open` and `load` arm one load on the address they were asked for; it begins when the
//! webview asks the library to allow a navigation to that address (the same request whether `open` or `load` caused it, and before the
//! redirect of an unlock link is followed), and it ends at the next page load that finishes. A page's own reload before then settles nothing,
//! and a newer load fails the one it supersedes.
//!
//! # No display
//!
//! The toolkit would panic, or end the process, when it cannot open a display. `gtk::init` is called first: it returns an error instead, and
//! then no toolkit is built and the factory handed to `work` fails with that cause, so the app runs headless (DESK-HEAD-001). Building the
//! toolkit runs inside `catch_unwind` as a last resort, so a panic of the builder is the same failure. The environment is never read: the
//! attempt is the test (DESK-HEAD-002).
//!
//! # Configuration
//!
//! `tauri.conf.json` declares no window, no capability and no frontend; the page is the server's own address, an external URL. The app
//! registers no plugin and no command. The webview's storage is the directory the library hands the factory (DESK-WV-007). The build
//! needs no build script: it names the one directory Tauri's code generation writes into with `OUT_DIR` (`scripts/app-build-in-container.sh`).
use crate::lifecycle::{DialogAnswer, DialogOutcome, on_dialog};
use crate::shell::{
    CloseAnswer, CloseDialog, NavigationAnswer, NewWindowAnswer, Window, WindowError, WindowEvents,
    WindowFactory,
};
use gtk::prelude::*;
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, RunEvent, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};

/// The configuration text, named so that a change of `tauri.conf.json` recompiles this module and with it the generated context: the code
/// generation has no build script to tell cargo about the file.
const _CONFIGURATION: &str = include_str!("../tauri.conf.json");

const LABEL: &str = "main";
const TITLE: &str = "cohost";
/// The most `open` and `load` wait for the page's load to finish.
const LOAD_LIMIT: Duration = Duration::from_secs(60);
/// The app's thread has room for the runtime's deepest recursion, whatever the platform's default for a spawned thread is.
const APP_THREAD_STACK: usize = 8 << 20;

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the one load in flight is waiting for.
type Loaded = Result<(), String>;

/// The load in flight: the address it was asked for, whether the webview has begun a navigation to it, and where its outcome goes.
#[derive(Default)]
struct Load {
    address: Option<Url>,
    begun: bool,
    outcome: Option<Sender<Loaded>>,
}

#[derive(Default)]
struct Loads(Mutex<Load>);

impl Loads {
    /// Starts a load of `address`; a load still in flight fails, superseded. The receiver is the new load's.
    fn arm(&self, address: Url) -> Receiver<Loaded> {
        let (tx, rx) = channel();
        let mut load = locked(&self.0);
        if let Some(old) = load.outcome.take() {
            let _ = old.send(Err("a newer load replaced this one".to_string()));
        }
        *load = Load {
            address: Some(address),
            begun: false,
            outcome: Some(tx),
        };
        rx
    }

    /// The webview asks to navigate to `address`: the armed load begins when it is the address asked for. Whether the library allowed the
    /// navigation (`allowed`) fails a load whose own address it refused.
    fn navigation(&self, address: &Url, allowed: bool) {
        let mut load = locked(&self.0);
        if load.begun || load.outcome.is_none() || load.address.as_ref() != Some(address) {
            return;
        }
        if allowed {
            load.begun = true;
        } else if let Some(tx) = load.outcome.take() {
            let _ = tx.send(Err("the navigation to the address was refused".to_string()));
        }
    }

    /// A page load finished: it ends the armed load once that has begun.
    fn finished(&self) {
        let mut load = locked(&self.0);
        if load.begun
            && let Some(tx) = load.outcome.take()
        {
            let _ = tx.send(Ok(()));
        }
    }

    fn fail(&self, cause: &str) {
        if let Some(tx) = locked(&self.0).outcome.take() {
            let _ = tx.send(Err(cause.to_string()));
        }
    }
}

struct Inner {
    app: AppHandle<Wry>,
    /// The directory the webview keeps its storage in (DESK-WV-007).
    webview_dir: PathBuf,
    window: Mutex<Option<WebviewWindow<Wry>>>,
    /// The window ended or was closed: no call reaches it any more.
    closed: AtomicBool,
    loads: Loads,
}

impl Inner {
    fn window(&self) -> Option<WebviewWindow<Wry>> {
        locked(&self.window).clone()
    }

    /// Marks the window as ended and lets go of it: no call reaches it afterwards, and a load in flight fails.
    fn end(&self) {
        self.closed.store(true, Ordering::SeqCst);
        locked(&self.window).take();
        self.loads.fail("the window ended");
    }

    fn navigate(&self, address: &str) -> Result<(), WindowError> {
        let url = Url::parse(address).map_err(|e| WindowError(format!("not an address: {e}")))?;
        let window = self.window().ok_or("the window is not open")?;
        window.navigate(url).map_err(|e| WindowError(e.to_string()))
    }
}

/// The close dialog and where its answer goes. A GTK widget is not `Send`: it lives on the loop's thread alone.
type OpenDialog = (gtk::MessageDialog, Sender<DialogAnswer>);

thread_local! {
    static DIALOG: RefCell<Option<OpenDialog>> = const { RefCell::new(None) };
}

/// Ends the open close dialog, if any, with `answer`. Runs on the loop's thread.
fn dismiss_dialog(answer: DialogAnswer) {
    if let Some((dialog, answers)) = DIALOG.with(|d| d.borrow_mut().take()) {
        let _ = answers.send(answer);
        // GTK's own way to end a dialog for good; nothing reads the widget afterwards.
        unsafe { dialog.destroy() };
    }
}

/// The answer a response of the dialog stands for: the library's `DialogAnswer`. GTK reports Escape and the window's own close button alike
/// as a delete event.
fn answer_of(response: gtk::ResponseType) -> DialogAnswer {
    match response {
        gtk::ResponseType::Yes => DialogAnswer::of_confirmed(true),
        gtk::ResponseType::DeleteEvent => DialogAnswer::Escape,
        _ => DialogAnswer::of_confirmed(false),
    }
}

/// The dialog's button for the library's default: the one whose answer stops the app is Yes, any other is No.
fn response_of(default: DialogAnswer) -> gtk::ResponseType {
    if on_dialog(default) == DialogOutcome::Stop {
        gtk::ResponseType::Yes
    } else {
        gtk::ResponseType::No
    }
}

/// Shows the close dialog, modal and transient for `window` when there is one. Runs on the loop's thread.
fn present_dialog(
    message: &str,
    default: gtk::ResponseType,
    window: Option<&WebviewWindow<Wry>>,
    answers: Sender<DialogAnswer>,
) {
    dismiss_dialog(DialogAnswer::Closed);
    let mut builder = gtk::MessageDialog::builder()
        .message_type(gtk::MessageType::Warning)
        .buttons(gtk::ButtonsType::YesNo)
        .text(message)
        .title(TITLE)
        .modal(true);
    if let Some(parent) = window.and_then(|w| w.gtk_window().ok()) {
        builder = builder.transient_for(&parent);
    }
    let dialog = builder.build();
    dialog.set_default_response(default);
    if let Some(button) = dialog.widget_for_response(default) {
        button.grab_focus();
    }
    dialog.connect_response(|_, response| dismiss_dialog(answer_of(response)));
    DIALOG.with(|d| *d.borrow_mut() = Some((dialog.clone(), answers)));
    dialog.present();
}

/// One window of the toolkit, made by the factory `run_with_window_layer` hands out.
struct TauriWindow(Arc<Inner>);

fn wait(loaded: &Receiver<Loaded>) -> Result<(), WindowError> {
    match loaded.recv_timeout(LOAD_LIMIT) {
        Ok(outcome) => outcome.map_err(WindowError),
        Err(_) => Err("the page did not finish loading in time".into()),
    }
}

// @spec DESK-LAY-006, DESK-LAY-005, DESK-PROC-007, DESK-WV-002, DESK-WV-007
impl Window for TauriWindow {
    fn open(&self, first_url: &str, events: Arc<dyn WindowEvents>) -> Result<(), WindowError> {
        let inner = &self.0;
        if inner.closed.load(Ordering::SeqCst) {
            return Err("the window was closed".into());
        }
        let url = Url::parse(first_url).map_err(|e| WindowError(format!("not an address: {e}")))?;
        let loaded = inner.loads.arm(url.clone());
        let window = WebviewWindowBuilder::new(&inner.app, LABEL, WebviewUrl::External(url))
            .title(TITLE)
            .inner_size(1280.0, 800.0)
            .data_directory(inner.webview_dir.clone())
            .on_navigation({
                let (events, inner) = (events.clone(), inner.clone());
                move |address| {
                    let allowed = events.on_navigation(address.as_str()) == NavigationAnswer::Allow;
                    inner.loads.navigation(address, allowed);
                    allowed
                }
            })
            .on_new_window({
                let (events, inner) = (events.clone(), inner.clone());
                move |address, _features| match events.on_new_window(address.as_str()) {
                    NewWindowAnswer::NavigateHere(address) => {
                        // Posted to the loop, to run after this callback has returned.
                        let target = inner.clone();
                        let _ = inner.app.run_on_main_thread(move || {
                            let _ = target.navigate(&address);
                        });
                        NewWindowResponse::Deny
                    }
                    NewWindowAnswer::Deny => NewWindowResponse::Deny,
                }
            })
            .on_page_load({
                let inner = inner.clone();
                move |_, page| {
                    if matches!(page.event(), PageLoadEvent::Finished)
                        && page.url().scheme() != "about"
                    {
                        inner.loads.finished();
                    }
                }
            })
            .build()
            .map_err(|e| WindowError(e.to_string()))?;
        window.on_window_event({
            let inner = inner.clone();
            move |event| match event {
                WindowEvent::CloseRequested { api, .. } => {
                    if events.on_close_requested() == CloseAnswer::Cancel {
                        api.prevent_close();
                    }
                }
                WindowEvent::Destroyed => {
                    // Before `on_ended`, so a call made after it finds the window gone.
                    inner.end();
                    dismiss_dialog(DialogAnswer::Closed);
                    events.on_ended();
                }
                _ => {}
            }
        });
        *locked(&inner.window) = Some(window);
        wait(&loaded)
    }

    fn load(&self, address: &str) -> Result<(), WindowError> {
        let inner = &self.0;
        if inner.closed.load(Ordering::SeqCst) {
            return Err("the window was closed".into());
        }
        let url = Url::parse(address).map_err(|e| WindowError(format!("not an address: {e}")))?;
        let loaded = inner.loads.arm(url.clone());
        inner.navigate(url.as_str()).inspect_err(|_| {
            inner.loads.fail("the window is not open");
        })?;
        wait(&loaded)
    }

    fn raise(&self) {
        if let Some(window) = self.0.window() {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }

    fn show_close_dialog(&self, dialog: &CloseDialog) -> DialogAnswer {
        let inner = self.0.clone();
        if inner.closed.load(Ordering::SeqCst) {
            return DialogAnswer::Closed;
        }
        let (tx, answers) = channel();
        let (message, default, window) = (
            dialog.message.clone(),
            response_of(dialog.default),
            inner.window(),
        );
        let app = inner.app.clone();
        let posted = app.run_on_main_thread(move || {
            // A close that came after the check above has already been posted ahead of this: the window is gone, so there is no dialog.
            if inner.closed.load(Ordering::SeqCst) {
                let _ = tx.send(DialogAnswer::Closed);
            } else {
                present_dialog(&message, default, window.as_ref(), tx);
            }
        });
        if posted.is_err() {
            return DialogAnswer::Closed;
        }
        // A closure the loop drops unrun (it has ended) drops the sender, which is an answer of `Closed` as well.
        answers.recv().unwrap_or(DialogAnswer::Closed)
    }

    fn close(&self) {
        let inner = &self.0;
        inner.closed.store(true, Ordering::SeqCst);
        inner.loads.fail("the window was closed");
        let _ = inner
            .app
            .run_on_main_thread(|| dismiss_dialog(DialogAnswer::Closed));
        if let Some(window) = locked(&inner.window).take() {
            let _ = window.destroy();
        }
    }
}

/// The app as the window layer runs it: the toolkit owns the calling (main) thread and `work` runs on another with the factory of the window.
/// When the toolkit cannot start (no display, or a failure of its builder), `work` runs here with a factory that fails with that cause.
// @spec DESK-LAY-006, DESK-HEAD-001, DESK-HEAD-002
pub fn run_with_window_layer(work: impl FnOnce(WindowFactory) -> i32 + Send + 'static) -> i32 {
    match start_toolkit() {
        Ok(app) => run_toolkit(app, work),
        Err(cause) => {
            let cause = WindowError(cause);
            work(Arc::new(move |_| Err(cause.clone())))
        }
    }
}

fn start_toolkit() -> Result<tauri::App<Wry>, String> {
    gtk::init().map_err(|e| format!("the display could not be opened: {e}"))?;
    let built = catch_unwind(AssertUnwindSafe(|| {
        tauri::Builder::default().build(tauri::generate_context!())
    }));
    match built {
        Ok(Ok(app)) => Ok(app),
        Ok(Err(e)) => Err(format!("the window toolkit could not start: {e}")),
        Err(_) => Err("the window toolkit panicked while starting".to_string()),
    }
}

/// Ends the event loop, with the status `work` returned, when `work` has returned or has panicked (the status is then 1).
struct EndLoop {
    app: AppHandle<Wry>,
    status: Arc<AtomicI32>,
}

impl Drop for EndLoop {
    fn drop(&mut self) {
        self.app.exit(self.status.load(Ordering::SeqCst));
    }
}

fn run_toolkit(
    app: tauri::App<Wry>,
    work: impl FnOnce(WindowFactory) -> i32 + Send + 'static,
) -> i32 {
    let status = Arc::new(AtomicI32::new(1));
    let handle = app.handle().clone();
    let factory: WindowFactory = Arc::new(move |webview_dir: &Path| {
        Ok(Arc::new(TauriWindow(Arc::new(Inner {
            app: handle.clone(),
            webview_dir: webview_dir.to_path_buf(),
            window: Mutex::new(None),
            closed: AtomicBool::new(false),
            loads: Loads::default(),
        }))) as Arc<dyn Window>)
    });
    let end = EndLoop {
        app: app.handle().clone(),
        status: status.clone(),
    };
    let finished = status.clone();
    let worker = std::thread::Builder::new()
        .name("cohost-app".into())
        .stack_size(APP_THREAD_STACK)
        .spawn(move || {
            let _end = end;
            finished.store(work(factory), Ordering::SeqCst);
        });
    if let Err(e) = worker {
        eprintln!("cohost: cannot start the app's thread: {e}");
        return 1;
    }
    // The library decides when the app ends: a window closed on its own (the user's close the library allowed, or one it destroyed) must not
    // end the loop, so an exit the user asked for (no code) is prevented; `EndLoop`'s exit carries a code and is not.
    app.run_return(|_, event| {
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    status.load(Ordering::SeqCst)
}
