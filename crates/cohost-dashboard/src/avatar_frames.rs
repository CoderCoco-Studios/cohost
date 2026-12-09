//! The avatar-frame read of the bus port (DSRV-WS-013, DSRV-WS-020 to -024).
use crate::bus::{BoxFut, FrameHandler, FrameStop};
use crate::events::Json;
use cohost_bus::BusError;
use cohost_bus::transport::StreamEntry;
use std::sync::Arc;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tracing::Dispatch;

/// The reads one `tail_avatar_frames` call makes, on a reader of its own.
pub trait FrameReader: Send + Sync + 'static {
    fn read(
        &self,
        from_id: &str,
        count: usize,
        block_ms: u64,
    ) -> BoxFut<'_, Result<Option<Vec<StreamEntry>>, BusError>>;
    fn close(&self);
}

/// The frame an entry holds, or `None` when it does not decode.
pub fn decode_entry(_entry: &StreamEntry) -> Option<Json> {
    None
}

/// Runs the read loop as a task on `runtime`.
pub fn tail(
    _reader: Arc<dyn FrameReader>,
    _handler: FrameHandler,
    runtime: &Handle,
    _dispatch: Dispatch,
) -> (FrameStop, JoinHandle<()>) {
    (Arc::new(|| {}), runtime.spawn(async {}))
}
