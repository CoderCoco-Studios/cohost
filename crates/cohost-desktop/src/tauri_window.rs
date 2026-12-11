//! The window layer (DESK-LAY-006): Tauri behind the window trait. It creates the window, forwards the window's events to the `WindowEvents` it
//! is handed and applies the library's answers. It holds no branch of its own on a rule of the desktop-app specs: every address goes to
//! `on_navigation` or `on_new_window`, a close request goes to `on_close_requested`, and the dialog's text and what its answer means come from
//! the library (`CloseDialog`, `DialogAnswer::of_confirmed`). Compiled only with the cargo feature `window`, in the container build.
//!
//! # Threads (the contract of `shell`)
//!
//! The toolkit's event loop owns the process's main thread, because GTK requires it. `run_with_window_layer` is called from `main` on that
//! thread: it starts the toolkit, runs the app's `work` (the tokio runtime and `run`) on a thread of its own, runs the event loop until `work`
//! returns, and returns `work`'s status. The `Window` methods are called from the runtime's blocking pool: each posts its work to the loop and
//! waits for the answer, and the toolkit's callbacks run on the loop's thread and return at once. No method waits on the loop from the loop.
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
//! `tauri.conf.json` declares no window, no capability and no frontend; the page is the server's own address, an external URL. The build
//! needs no build script: it names the one directory Tauri's code generation writes into with `OUT_DIR` (`scripts/app-build-in-container.sh`).
use crate::lifecycle::DialogAnswer;
use crate::shell::{
    CloseAnswer, CloseDialog, NavigationAnswer, NewWindowAnswer, Window, WindowError, WindowEvents,
    WindowFactory,
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, RunEvent, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// The configuration text, named so that a change of `tauri.conf.json` recompiles this module and with it the generated context: the code
/// generation has no build script to tell cargo about the file.
const _CONFIGURATION: &str = include_str!("../tauri.conf.json");

const LABEL: &str = "main";
const TITLE: &str = "cohost";
/// The most `open` and `load` wait for the page's load to finish.
const LOAD_LIMIT: Duration = Duration::from_secs(60);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the one load in flight is waiting for.
type Loaded = Result<(), String>;

#[derive(Default)]
struct Waiter(Mutex<Option<Sender<Loaded>>>);

impl Waiter {
    fn arm(&self) -> Receiver<Loaded> {
        let (tx, rx) = channel();
        *locked(&self.0) = Some(tx);
        rx
    }

    fn settle(&self, outcome: Loaded) {
        if let Some(tx) = locked(&self.0).take() {
            let _ = tx.send(outcome);
        }
    }
}

struct Inner {
    app: AppHandle<Wry>,
    window: Mutex<Option<WebviewWindow<Wry>>>,
    closed: AtomicBool,
    loaded: Waiter,
    /// Where the open close dialog's answer goes; `close` answers it `Closed` through the same channel.
    dialog: Mutex<Option<Sender<DialogAnswer>>>,
}

impl Inner {
    fn window(&self) -> Option<WebviewWindow<Wry>> {
        locked(&self.window).clone()
    }

    fn end_dialog(&self) {
        if let Some(tx) = locked(&self.dialog).take() {
            let _ = tx.send(DialogAnswer::Closed);
        }
    }

    fn navigate(&self, address: &str) -> Result<(), WindowError> {
        let url = Url::parse(address).map_err(|e| WindowError(format!("not an address: {e}")))?;
        let window = self.window().ok_or("the window is not open")?;
        window.navigate(url).map_err(|e| WindowError(e.to_string()))
    }
}

/// One window of the toolkit, made by the factory `run_with_window_layer` hands out.
struct TauriWindow(Arc<Inner>);

fn wait(loaded: &Receiver<Loaded>) -> Result<(), WindowError> {
    match loaded.recv_timeout(LOAD_LIMIT) {
        Ok(outcome) => outcome.map_err(WindowError),
        Err(_) => Err("the page did not finish loading in time".into()),
    }
}

// @spec DESK-LAY-006, DESK-LAY-005, DESK-PROC-007, DESK-WV-002
impl Window for TauriWindow {
    fn open(&self, first_url: &str, events: Arc<dyn WindowEvents>) -> Result<(), WindowError> {
        let inner = &self.0;
        if inner.closed.load(Ordering::SeqCst) {
            return Err("the window was closed".into());
        }
        let url = Url::parse(first_url).map_err(|e| WindowError(format!("not an address: {e}")))?;
        let loaded = inner.loaded.arm();
        let window = WebviewWindowBuilder::new(&inner.app, LABEL, WebviewUrl::External(url))
            .title(TITLE)
            .inner_size(1280.0, 800.0)
            .on_navigation({
                let events = events.clone();
                move |address| events.on_navigation(address.as_str()) == NavigationAnswer::Allow
            })
            .on_new_window({
                let (events, inner) = (events.clone(), inner.clone());
                move |address, _features| match events.on_new_window(address.as_str()) {
                    NewWindowAnswer::NavigateHere(address) => {
                        // From another thread: the navigation is posted to the loop after this callback has returned.
                        let inner = inner.clone();
                        std::thread::spawn(move || {
                            let _ = inner.navigate(&address);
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
                        inner.loaded.settle(Ok(()));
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
                    inner.loaded.settle(Err("the window ended".to_string()));
                    inner.end_dialog();
                    events.on_ended();
                }
                _ => {}
            }
        });
        *locked(&inner.window) = Some(window);
        wait(&loaded)
    }

    fn load(&self, address: &str) -> Result<(), WindowError> {
        if self.0.closed.load(Ordering::SeqCst) {
            return Err("the window was closed".into());
        }
        let loaded = self.0.loaded.arm();
        self.0.navigate(address)?;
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
        let inner = &self.0;
        let (tx, answers) = channel();
        *locked(&inner.dialog) = Some(tx.clone());
        if inner.closed.load(Ordering::SeqCst) {
            inner.end_dialog();
            return DialogAnswer::Closed;
        }
        let mut builder = inner
            .app
            .dialog()
            .message(dialog.message.clone())
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::YesNo);
        if let Some(window) = inner.window() {
            builder = builder.parent(&window);
        }
        builder.show(move |confirmed| {
            let _ = tx.send(DialogAnswer::of_confirmed(confirmed));
        });
        let answer = answers.recv().unwrap_or(DialogAnswer::Closed);
        locked(&inner.dialog).take();
        answer
    }

    fn close(&self) {
        let inner = &self.0;
        inner.closed.store(true, Ordering::SeqCst);
        inner.end_dialog();
        inner
            .loaded
            .settle(Err("the window was closed".to_string()));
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
            work(Arc::new(move || Err(cause.clone())))
        }
    }
}

fn start_toolkit() -> Result<tauri::App<Wry>, String> {
    gtk::init().map_err(|e| format!("the display could not be opened: {e}"))?;
    let built = catch_unwind(AssertUnwindSafe(|| {
        tauri::Builder::default()
            .plugin(tauri_plugin_dialog::init())
            .build(tauri::generate_context!())
    }));
    match built {
        Ok(Ok(app)) => Ok(app),
        Ok(Err(e)) => Err(format!("the window toolkit could not start: {e}")),
        Err(_) => Err("the window toolkit panicked while starting".to_string()),
    }
}

/// Ends the event loop when `work` has returned or has panicked.
struct EndLoop(AppHandle<Wry>);

impl Drop for EndLoop {
    fn drop(&mut self) {
        self.0.exit(0);
    }
}

fn run_toolkit(
    app: tauri::App<Wry>,
    work: impl FnOnce(WindowFactory) -> i32 + Send + 'static,
) -> i32 {
    let status = Arc::new(AtomicI32::new(1));
    let handle = app.handle().clone();
    let factory: WindowFactory = Arc::new(move || {
        Ok(Arc::new(TauriWindow(Arc::new(Inner {
            app: handle.clone(),
            window: Mutex::new(None),
            closed: AtomicBool::new(false),
            loaded: Waiter::default(),
            dialog: Mutex::new(None),
        }))) as Arc<dyn Window>)
    });
    let end = EndLoop(app.handle().clone());
    let finished = status.clone();
    let worker = std::thread::Builder::new()
        .name("cohost-app".into())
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
