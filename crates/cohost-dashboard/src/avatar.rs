//! The avatar half of the config host: the model store and the applied view built over the data directory the server was started with,
//! and the `ConfigHost` whose `renderer` save runs inside the applied view's lock (DSRV-RTE-056, DSRV-RTE-077, DSRV-RTE-084).
use crate::applied::AppliedView;
use crate::bus::BoxFut;
use crate::config::{ConfigHost, Framing, RendererSave};
use crate::models::{ModelLimits, ModelStore, models_dir};
use crate::routes::Fail;
use crate::stack::StackService;
use axum::response::Response;
use std::path::Path;
use std::sync::Arc;

/// The model store, the applied view and the limits of an upload.
pub struct AvatarModels {
    pub store: Arc<ModelStore>,
    pub applied: Arc<AppliedView>,
    pub limits: ModelLimits,
}

impl AvatarModels {
    /// The store over `<data_dir>/dashboard/avatar-models`. The data directory is the caller's, given explicitly and never looked up
    /// here, so the refusal of the default lookup under `COHOST_TEST_ENV` stays in force (DSRV-RTE-077).
    // @spec DSRV-RTE-077
    pub fn new(data_dir: &Path, limits: ModelLimits) -> AvatarModels {
        AvatarModels {
            store: Arc::new(ModelStore::new(models_dir(data_dir))),
            applied: Arc::new(AppliedView::new()),
            limits,
        }
    }

    /// Sweeps the folder, lists the models that load and sets the applied view from the stored `renderer` section; a folder that cannot
    /// be read is the error (DASH-AV-MDL-031, DASH-AV-AVR-023, DSRV-RTE-084).
    // @spec DSRV-RTE-084, DASH-AV-MDL-031, DASH-AV-AVR-023
    pub async fn start(&self, renderer: &Framing) -> Result<(), Fail> {
        self.store.sweep_async().await?;
        let models = self.store.loadable_async().await?;
        self.applied.start(renderer, &models);
        Ok(())
    }
}

/// The host the server installs. Its `renderer` save is `applied.lock.run` of the Node server: the lock is taken, the models that load
/// are listed on the blocking pool, the save runs with them and, when it committed, the applied view is set from the saved section, all
/// before the lock is released. With a stack service the host also reads the derivation again after a committed save and reports the
/// running isolation overrides (DSRV-RTE-075, DSRV-RTE-076); without one it reports no override and reads nothing again.
pub struct AvatarHost {
    models: Arc<AvatarModels>,
    stack: Option<Arc<StackService>>,
}

impl AvatarHost {
    pub fn new(models: Arc<AvatarModels>) -> AvatarHost {
        AvatarHost {
            models,
            stack: None,
        }
    }

    /// The host of a server whose stack service reads the derivation and the running overrides (DSRV-RTE-075, DSRV-RTE-076).
    pub fn with_stack(models: Arc<AvatarModels>, stack: Arc<StackService>) -> AvatarHost {
        AvatarHost {
            models,
            stack: Some(stack),
        }
    }
}

impl ConfigHost for AvatarHost {
    // @spec DSRV-RTE-056, DASH-AV-MDL-037, DASH-AV-AVR-024
    fn renderer_save<'a>(&'a self, save: RendererSave<'a>) -> BoxFut<'a, Result<Response, Fail>> {
        Box::pin(async move {
            let _lock = self.models.applied.lock().await;
            let models = self.models.store.loadable_async().await?;
            let outcome = save(models.clone()).await?;
            if let Some(committed) = outcome.committed {
                if let Some(framing) = committed.framing {
                    self.models.applied.apply(&framing, &models);
                }
                if let Some(stack) = &self.stack {
                    stack.rederive().await;
                }
            }
            Ok(outcome.response)
        })
    }

    // @spec DSRV-RTE-075
    fn saved<'a>(&'a self) -> BoxFut<'a, ()> {
        Box::pin(async move {
            if let Some(stack) = &self.stack {
                stack.rederive().await;
            }
        })
    }

    // @spec DSRV-RTE-076
    fn running_overrides(&self, section: &str) -> serde_json::Map<String, serde_json::Value> {
        self.stack
            .as_ref()
            .map(|s| s.running_overrides(section))
            .unwrap_or_default()
    }
}
