//! `GET /config/schema`, `GET /config/:section` and `PUT /config/:section`, answered as the Node server's `settings.ts` answers them
//! (DSRV-RTE-044 to -057): the section editor over the settings store, served on the full surface only.
use serde_json::{Map, Value};
use std::sync::Arc;

/// A stored avatar model that loads, with its version (DASH-AV-MDL-004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loadable {
    pub name: String,
    pub version: String,
}

/// The `renderer` section's values the applied view takes (DASH-AV-AVR-023, DASH-AV-AVR-024).
#[derive(Debug, Clone, PartialEq)]
pub struct Framing {
    pub model: String,
    pub zoom: f64,
    pub offset_y: f64,
    pub turn: f64,
}

/// What the config routes take from the parts of the server later slices build (DSRV-RTE-054): the models that load, the isolation
/// overrides the running units were started with, and the two things that follow a committed save. The defaults are those of a server
/// with no model installed and no stack status.
pub trait ConfigHost: Send + Sync {
    /// The models the avatar model store lists without an `error`.
    fn loadable_models(&self) -> Vec<Loadable> {
        Vec::new()
    }
    /// The override name to the ids of the running units, in manifest order, whose container was started with it, for the units that
    /// declare `section` (MOD-CFG-018).
    fn running_overrides(&self, _section: &str) -> Map<String, Value> {
        Map::new()
    }
    /// A committed `renderer` save: the applied view is set from the saved section (DASH-AV-AVR-024).
    fn applied(&self, _framing: &Framing, _models: &[Loadable]) {}
    /// A committed save of any section: the stack's derivation is read again (DASH-HOST-STACK-018).
    fn saved(&self) {}
}

/// The host of a server with no model installed and no stack status.
pub struct NoHost;

impl ConfigHost for NoHost {}

/// The default host, as the app state holds it.
pub fn no_host() -> Arc<dyn ConfigHost> {
    Arc::new(NoHost)
}
