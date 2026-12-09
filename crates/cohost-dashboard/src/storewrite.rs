//! The settings store's write path for the routes that save a document or a setting (DSRV-RTE-026 to -028).
use crate::events::Json;
use cohost_store::error::StoreError;
use cohost_store::store::{Store, StoreChange, WriteOptions, WriteResult};
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// The store as the routes share it.
pub type SharedStore = Arc<Mutex<Store>>;

/// The store's write with the dashboard's retry (DSRV-RTE-026).
// @spec DSRV-RTE-026
pub async fn write_with_retry(
    _store: &SharedStore,
    _change: StoreChange,
    _opts: WriteOptions,
) -> Result<WriteResult, StoreError> {
    unimplemented!()
}

/// The text a value reaches the store as (DSRV-RTE-027).
// @spec DSRV-RTE-027
pub fn boundary_text(_value: &Json) -> String {
    unimplemented!()
}

/// A value read from the store, as JavaScript holds it (DSRV-RTE-028).
// @spec DSRV-RTE-028
pub fn from_boundary(_value: &Value) -> Json {
    unimplemented!()
}
