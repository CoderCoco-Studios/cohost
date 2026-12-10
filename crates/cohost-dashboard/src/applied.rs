//! The applied view, as `services/dashboard/src/applied.ts` keeps it: what the renderer shows now, set at start from the stored
//! `renderer.*` and after each committed save of `renderer`, with the lock that orders a save with the avatar routes' writes and the
//! listeners the relay hooks (DASH-AV-AVR-021, -023, -024, -027, -028).
use crate::config::{Framing, Loadable};
use crate::models::same_model;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The applied model's stored name and version (DASH-AV-MDL-004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedModel {
    pub name: String,
    pub version: String,
}

/// The applied view: what the renderer shows now (DASH-AV-AVR-023 to -029).
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The applied model, or `None` when none is applied.
    pub model: Option<AppliedModel>,
    /// The `renderer.model` name the file held at the last start or successful save, kept for the settings note.
    pub configured_model: String,
    pub zoom: f64,
    pub offset_y: f64,
    pub turn: f64,
}

type Listener = Arc<dyn Fn(&Applied) + Send + Sync>;

/// The listeners in the order they were added, as the `Set` of `applied.ts` holds them: a push walks the live list by position, so a
/// listener removed before its turn is skipped and one added during the push is visited (DSRV-RTE-086). A removal during a push leaves a
/// hole, so that no position moves under a walker; the holes are closed when the last push ends.
#[derive(Default)]
struct Listeners {
    slots: Vec<Option<(u64, Listener)>>,
    walking: usize,
}

/// The model a selection names among the loadable ones, without regard to ASCII case.
fn resolve<'a>(models: &'a [Loadable], name: &str) -> Option<&'a Loadable> {
    models.iter().find(|m| same_model(&m.name, name))
}

/// The applied view: one record, a lock and the listeners of its changes.
pub struct AppliedView {
    /// Held across an upload's commit, a delete and the listing, the save and the apply of a `renderer` save (DASH-AV-AVR-028); a
    /// `tokio` mutex gives itself to its waiters in the order they asked and is free when its holder ends however it ends (DSRV-RTE-083).
    lock: tokio::sync::Mutex<()>,
    state: Mutex<Applied>,
    listeners: Mutex<Listeners>,
    next_listener: AtomicU64,
}

impl Default for AppliedView {
    fn default() -> Self {
        Self::new()
    }
}

impl AppliedView {
    pub fn new() -> AppliedView {
        AppliedView {
            lock: tokio::sync::Mutex::new(()),
            state: Mutex::new(Applied {
                model: None,
                configured_model: String::new(),
                zoom: 1.0,
                offset_y: 0.0,
                turn: 0.0,
            }),
            listeners: Mutex::new(Listeners::default()),
            next_listener: AtomicU64::new(0),
        }
    }

    /// Takes the lock (DASH-AV-AVR-028, DSRV-RTE-083).
    // @spec DSRV-RTE-083
    pub async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.lock.lock().await
    }

    pub fn get(&self) -> Applied {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Calls `f` with the view after each change (the relay's hook, DASH-AV-AVR-021); the id stops it.
    pub fn on_change(&self, f: impl Fn(&Applied) + Send + Sync + 'static) -> u64 {
        let id = self.next_listener.fetch_add(1, Ordering::SeqCst);
        self.listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .slots
            .push(Some((id, Arc::new(f))));
        id
    }

    /// Stops a listener; one stopped during a push that has not reached it yet is not called by that push (DSRV-RTE-086).
    // @spec DSRV-RTE-086
    pub fn off(&self, id: u64) {
        let mut l = self.listeners.lock().unwrap_or_else(|e| e.into_inner());
        let walking = l.walking > 0;
        for slot in l.slots.iter_mut() {
            if slot.as_ref().is_some_and(|(i, _)| *i == id) {
                *slot = None;
            }
        }
        if !walking {
            l.slots.retain(Option::is_some);
        }
    }

    /// Sets the view at start from `renderer.*`; a `renderer.model` naming no loadable model logs a warning (DASH-AV-AVR-023).
    // @spec DASH-AV-AVR-023
    pub fn start(&self, f: &Framing, models: &[Loadable]) {
        if !f.model.is_empty() && resolve(models, &f.model).is_none() {
            tracing::warn!(key = "renderer.model", model = %f.model, "renderer.model names no stored model that loads: the renderer shows no model");
        }
        self.apply(f, models);
    }

    /// Sets the view from a saved `renderer` section, before the save answers, and pushes it to the listeners (DASH-AV-AVR-024).
    // @spec DASH-AV-AVR-024
    pub fn apply(&self, f: &Framing, models: &[Loadable]) {
        let model = if f.model.is_empty() {
            None
        } else {
            resolve(models, &f.model)
        };
        self.set(Applied {
            model: model.map(|m| AppliedModel {
                name: m.name.clone(),
                version: m.version.clone(),
            }),
            configured_model: f.model.clone(),
            zoom: f.zoom,
            offset_y: f.offset_y,
            turn: f.turn,
        });
    }

    /// After an upload replaced a file: the applied model's version follows the new file (DASH-AV-AVR-027).
    // @spec DASH-AV-AVR-027
    pub fn refresh(&self, models: &[Loadable]) {
        let now = self.get();
        let Some(cur) = &now.model else { return };
        if let Some(m) = resolve(models, &cur.name).filter(|m| m.version != cur.version) {
            self.set(Applied {
                model: Some(AppliedModel {
                    name: m.name.clone(),
                    version: m.version.clone(),
                }),
                ..now
            });
        }
    }

    // A listener that panics is logged and skipped: the change is already committed, so no caller sees its failure (DASH-AV-AVR-021). The
    // push walks the live list (DSRV-RTE-086), taking the list's lock only to read one slot, never across a listener's call.
    // @spec DSRV-RTE-086
    fn set(&self, next: Applied) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = next.clone();
        struct Walk<'a>(&'a Mutex<Listeners>);
        impl Walk<'_> {
            fn at(&self, i: usize) -> Option<Option<Listener>> {
                let l = self.0.lock().unwrap_or_else(|e| e.into_inner());
                l.slots.get(i).map(|s| s.as_ref().map(|(_, f)| f.clone()))
            }
        }
        impl Drop for Walk<'_> {
            fn drop(&mut self) {
                let mut l = self.0.lock().unwrap_or_else(|e| e.into_inner());
                l.walking -= 1;
                if l.walking == 0 {
                    l.slots.retain(Option::is_some);
                }
            }
        }
        self.listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .walking += 1;
        let walk = Walk(&self.listeners);
        let mut i = 0;
        while let Some(slot) = walk.at(i) {
            i += 1;
            let Some(f) = slot else { continue };
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| f(&next))) {
                let why = payload
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "a listener panicked".into());
                tracing::warn!(err = %why, "an applied-view listener failed; the change is kept");
            }
        }
    }
}
