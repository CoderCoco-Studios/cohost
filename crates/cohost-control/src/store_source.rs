//! The settings store as the control plane's credential source (CTRL-RUNTIME-019 to -022): opened at first use with the control
//! plane's busy timeout (STORE-DB-003) and kept open for the process; projections go under the data folder. The store is
//! synchronous, so each call runs on a blocking thread, one at a time.

use crate::compose::StackRead;
use crate::provision::CredentialSource;
use cohost_store::delivery::{credentials_message, message_text, pocket_token};
use cohost_store::error::StoreError;
use cohost_store::projection::project_stack;
use cohost_store::store::{Profile, Store, StoreOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Builds the options the store is opened with; called at each open.
pub type MakeOptions = Arc<dyn Fn() -> StoreOptions + Send + Sync>;

pub struct StoreSource {
    data_dir: PathBuf,
    make: MakeOptions,
    store: Arc<Mutex<Option<Store>>>,
}

impl StoreSource {
    pub fn new(data_dir: PathBuf, make: MakeOptions) -> Self {
        Self {
            data_dir,
            make,
            store: Arc::new(Mutex::new(None)),
        }
    }

    /// Closes the store; the next call opens it again.
    // @spec CTRL-RUNTIME-021
    pub fn close(&self) {
        *self.store.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Runs `f` on the open store, opening it first (and staying closed when the open fails, so the next call tries again). A call that
    /// panicked may have left the connection inside a transaction, so the store it used is dropped (SQLite rolls the transaction back)
    /// and the next call opens a fresh one.
    // @spec CTRL-RUNTIME-019, CTRL-RUNTIME-020, CTRL-RUNTIME-022
    pub async fn with_store<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, String> {
        let (store, make) = (self.store.clone(), self.make.clone());
        tokio::task::spawn_blocking(move || {
            let mut guard = match store.lock() {
                Ok(g) => g,
                Err(poisoned) => {
                    // The lock stays poisoned until cleared; left so, every later call would drop and reopen the store.
                    store.clear_poison();
                    let mut g = poisoned.into_inner();
                    *g = None;
                    g
                }
            };
            if guard.is_none() {
                let mut opts = make();
                opts.profile = Profile::Other;
                *guard = Some(Store::open(&opts).map_err(|e| e.message)?);
            }
            f(guard.as_mut().expect("the store was just opened")).map_err(|e| e.message)
        })
        .await
        .map_err(|e| format!("the settings store call did not finish: {e}"))?
    }
}

impl CredentialSource for StoreSource {
    // @spec STORE-PROJ-003, STORE-SET-008
    async fn project(&self) -> Result<StackRead, String> {
        let data_dir = self.data_dir.clone();
        self.with_store(move |s| project_stack(s, &data_dir)).await
    }

    // @spec STORE-DLV-002
    async fn message(&self, unit: &str) -> Result<Option<String>, String> {
        let unit = unit.to_string();
        self.with_store(move |s| {
            credentials_message(s, &unit)?
                .map(|m| message_text(&m))
                .transpose()
        })
        .await
    }

    // @spec STORE-DLV-006
    async fn pocket_token(&self) -> Result<String, String> {
        self.with_store(|s| pocket_token(s)).await
    }
}
