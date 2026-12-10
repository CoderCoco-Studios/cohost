//! The dashboard's way to the bus: the few calls the feed and the heartbeat make, behind a port a test replaces with an in-memory
//! stream, and the port over `cohost-bus`'s transport. The transport reconnects after a failure, so a call made once Redis is back
//! succeeds (`ConnectMode::Reconnect` of the control crate's `BusLink`, which has no tail and keeps no entry ids, so the dashboard
//! opens the transport itself).
use cohost_bus::transport::{EntryFields, EventStream, RawEntry, Reader};
use cohost_bus::{BusError, Transport, TransportOptions};
use std::future::Future;
use std::pin::Pin;

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The stream-key prefix of a running stack (BUS-STREAM-008).
pub const DEFAULT_PREFIX: &str = "cohost";

/// Redis as the Node server reaches it when nothing names another (`urls.redis()`).
pub const DEFAULT_REDIS_URL: &str = "redis://127.0.0.1:6379";

/// `REDIS_URL` when it is set and not empty, as `envOr` reads it, otherwise the default.
pub fn redis_url_from_env() -> String {
    std::env::var("REDIS_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| DEFAULT_REDIS_URL.to_string())
}

pub trait BusPort: Send + Sync + 'static {
    /// The newest `count` entries of a stream, oldest first.
    fn recent(
        &self,
        stream: EventStream,
        count: usize,
    ) -> BoxFut<'_, Result<Vec<RawEntry>, BusError>>;
    /// A blocking read of up to `count` entries after `from_id` (`$` for the end of the stream), `None` when the block time passed
    /// with nothing to read.
    fn read(
        &self,
        stream: EventStream,
        from_id: String,
        count: usize,
        block_ms: u64,
    ) -> BoxFut<'_, Result<Option<Vec<RawEntry>>, BusError>>;
    fn append(
        &self,
        stream: EventStream,
        fields: EntryFields,
    ) -> BoxFut<'_, Result<String, BusError>>;
    /// Stores an injected upload: `SET <prefix>:upload:<id> <bytes> PX ttl_ms` (BUS-UPL-001).
    fn put_upload(
        &self,
        id: String,
        bytes: Vec<u8>,
        ttl_ms: u64,
    ) -> BoxFut<'_, Result<(), BusError>>;
    /// Ends every blocked read and closes the connection.
    fn close(&self) -> BoxFut<'_, ()>;
}

/// The port over a Redis connection: one shared connection for commands and one reader for each stream the feed follows.
pub struct RedisBus {
    transport: Transport,
    events: Reader,
    health: Reader,
}

impl RedisBus {
    /// Begins opening the connection in the background; never blocks or fails. Must be called inside a tokio runtime.
    pub fn new(url: &str, prefix: &str) -> RedisBus {
        let transport = Transport::new(
            url,
            TransportOptions {
                prefix: prefix.into(),
                fail_fast: false,
            },
        );
        let events = transport.open_reader();
        let health = transport.open_reader();
        RedisBus {
            transport,
            events,
            health,
        }
    }
}

impl BusPort for RedisBus {
    fn recent(
        &self,
        stream: EventStream,
        count: usize,
    ) -> BoxFut<'_, Result<Vec<RawEntry>, BusError>> {
        Box::pin(async move { self.transport.recent(stream, count).await })
    }

    fn read(
        &self,
        stream: EventStream,
        from_id: String,
        count: usize,
        block_ms: u64,
    ) -> BoxFut<'_, Result<Option<Vec<RawEntry>>, BusError>> {
        Box::pin(async move {
            let reader = match stream {
                EventStream::Events => &self.events,
                EventStream::Health => &self.health,
            };
            reader.read(stream, &from_id, count, block_ms).await
        })
    }

    fn append(
        &self,
        stream: EventStream,
        fields: EntryFields,
    ) -> BoxFut<'_, Result<String, BusError>> {
        Box::pin(async move { self.transport.append(stream, fields).await })
    }

    fn put_upload(
        &self,
        id: String,
        bytes: Vec<u8>,
        ttl_ms: u64,
    ) -> BoxFut<'_, Result<(), BusError>> {
        Box::pin(async move { self.transport.put_upload(&id, &bytes, ttl_ms).await })
    }

    fn close(&self) -> BoxFut<'_, ()> {
        Box::pin(async move { self.transport.close().await })
    }
}
