//! The dashboard's way to the bus: the few calls the feed and the heartbeat make, behind a port a test replaces with an in-memory
//! stream, and the port over `cohost-bus`'s transport. The transport reconnects after a failure, so a call made once Redis is back
//! succeeds (`ConnectMode::Reconnect` of the control crate's `BusLink`, which has no tail and keeps no entry ids, so the dashboard
//! opens the transport itself).
use crate::avatar_frames::{self, RedisFrameReader};
use cohost_bus::transport::{EntryFields, EventStream, RawEntry, Reader};
use cohost_bus::{BusError, Transport, TransportOptions};
use cohost_control::bus::BusLink;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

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

// @spec DSRV-WS-012
/// The handler of an avatar-frame read: called with each read's frames in stream order, as the JSON values the stream holds (DSRV-WS-012).
pub type FrameHandler = Arc<dyn Fn(Vec<crate::events::Json>) + Send + Sync>;

/// Ends a frame read; calling it again, or after the read ended, does nothing (DSRV-WS-012).
pub type FrameStop = Arc<dyn Fn() + Send + Sync>;

pub trait BusPort: Send + Sync + 'static {
    /// Follows the avatar-frame stream from its end: `handler` gets the frames of each read, nothing from before the call is replayed, and
    /// the returned stop ends the read (BUS-AVF-007, DSRV-WS-012).
    fn tail_avatar_frames(&self, handler: FrameHandler) -> FrameStop;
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
    /// Points a consumer group at the newest entry of the events stream, creating it (and the stream) there when it does not exist
    /// (BUS-GROUP-001): what the service controller's fresh start calls (DSRV-STK-018). A bus that cannot do it fails.
    fn reset_group(&self, _group: &str) -> BoxFut<'_, Result<(), BusError>> {
        Box::pin(async {
            Err(BusError::connection(
                "the bus cannot reset a consumer group",
            ))
        })
    }
    /// The newest `count` events of the events stream, oldest first, as the control crate's bus link reads them
    /// (`BusLink::recent_events`, CTRL-LAT-002): what the latency route hands to the report (DSRV-RTE-118). A port that holds entries
    /// and no connection decodes them as the link does.
    fn recent_events(&self, count: usize) -> BoxFut<'_, Result<Vec<serde_json::Value>, BusError>> {
        Box::pin(async move {
            let raw = self.recent(EventStream::Events, count).await?;
            Ok(BusLink::events_of(raw))
        })
    }
    /// Ends every blocked read and closes the connection.
    fn close(&self) -> BoxFut<'_, ()>;
}

/// The port over a Redis connection: one shared connection for commands and one reader for each stream the feed follows.
pub struct RedisBus {
    transport: Arc<Transport>,
    /// The control crate's link over the same connection, which reads the event history for the latency report (DSRV-RTE-118).
    link: BusLink,
    events: Reader,
    health: Reader,
    prefix: String,
    /// The runtime the avatar-frame reads run on: `tail_avatar_frames` is a plain call that may be made off the runtime's threads.
    runtime: tokio::runtime::Handle,
    /// The log the avatar-frame tails write to: a spawned task has no `tracing` dispatcher of its own, and the caller of
    /// `tail_avatar_frames` is not the bus's to choose, so the tails use the one in force when the bus was made, as the feed's do.
    dispatch: tracing::Dispatch,
    /// Set by `close`: ends every avatar-frame tail, a retry wait included, which `cohost-bus`'s readers do not announce.
    closed: tokio::sync::watch::Sender<bool>,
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
        let transport = Arc::new(transport);
        let events = transport.open_reader();
        let health = transport.open_reader();
        RedisBus {
            link: BusLink::over(transport.clone(), "dashboard"),
            transport,
            events,
            health,
            prefix: prefix.into(),
            runtime: tokio::runtime::Handle::current(),
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            closed: tokio::sync::watch::channel(false).0,
        }
    }
}

impl BusPort for RedisBus {
    // @spec DSRV-WS-013
    fn tail_avatar_frames(&self, handler: FrameHandler) -> FrameStop {
        let reader = RedisFrameReader::new(self.transport.open_reader(), &self.prefix);
        avatar_frames::tail(
            Arc::new(reader),
            handler,
            &self.runtime,
            self.dispatch.clone(),
            self.closed.subscribe(),
        )
        .0
    }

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

    fn reset_group(&self, group: &str) -> BoxFut<'_, Result<(), BusError>> {
        let group = group.to_string();
        Box::pin(async move {
            if !self.transport.create_group(&group).await? {
                self.transport.move_group_to_latest(&group).await?;
            }
            Ok(())
        })
    }

    // @spec DSRV-RTE-118
    fn recent_events(&self, count: usize) -> BoxFut<'_, Result<Vec<serde_json::Value>, BusError>> {
        Box::pin(async move { self.link.recent_events(count).await })
    }

    fn close(&self) -> BoxFut<'_, ()> {
        Box::pin(async move {
            self.closed.send_replace(true);
            self.transport.close().await;
        })
    }
}
