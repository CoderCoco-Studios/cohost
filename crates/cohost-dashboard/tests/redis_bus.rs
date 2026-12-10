//! The port over a Redis, below the relay: the avatar-frame stream's name, and `RedisBus::tail_avatar_frames` reading the stream a
//! producer writes (DSRV-WS-013). The Redis cases need `REDIS_URL` (default `redis://127.0.0.1:6379`) and skip with a message when
//! nothing answers there, as the tests of `cohost-bus` do; each uses a key prefix of its own and deletes its stream in every path.
mod common;
use cohost_dashboard::avatar_frames::stream_name;
use cohost_dashboard::bus::{BusPort, FrameHandler, RedisBus, redis_url_from_env};
use cohost_dashboard::events::Json;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

/// How long a wait on the real clock may take before the test fails instead of hanging.
const LIMIT: Duration = Duration::from_secs(20);

// @spec DSRV-WS-013
#[test]
fn the_stream_is_named_prefix_colon_avatar_dot_frames_as_frames_ts_names_it() {
    // `avatarFramesStream` of `packages/bus/src/frames.ts`: `${prefix}:avatar.frames`.
    assert_eq!(stream_name("cohost"), "cohost:avatar.frames");
    assert_eq!(stream_name("dsrv-test"), "dsrv-test:avatar.frames");
    assert_eq!(stream_name("a:b"), "a:b:avatar.frames");
}

/// A minimal RESP client: one command, the first line of its reply. The tests of this crate have no Redis client of their own.
struct Resp(TcpStream);

impl Resp {
    /// `None` (after saying why) when nothing answers at the URL, so that the test skips.
    async fn connect(name: &str) -> Option<(Resp, String)> {
        let url = redis_url_from_env();
        let rest = url.split("://").nth(1).unwrap_or(&url);
        let addr = rest.rsplit('@').next().unwrap_or(rest);
        let addr = addr.split('/').next().unwrap_or(addr).to_string();
        match tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(&addr)).await {
            Ok(Ok(s)) => Some((Resp(s), url)),
            _ => {
                eprintln!("SKIP {name}: Redis unreachable at {url} (set REDIS_URL)");
                None
            }
        }
    }

    async fn run(&mut self, args: &[&str]) -> String {
        let mut cmd = format!("*{}\r\n", args.len()).into_bytes();
        for a in args {
            cmd.extend_from_slice(format!("${}\r\n{a}\r\n", a.len()).as_bytes());
        }
        self.0.write_all(&cmd).await.unwrap();
        let mut buf = [0u8; 256];
        let n = self.0.read(&mut buf).await.unwrap();
        let reply = String::from_utf8_lossy(&buf[..n]).to_string();
        assert!(!reply.starts_with('-'), "Redis refused {args:?}: {reply}");
        reply
    }
}

fn unique_prefix(name: &str) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(
        "dsrvtest-{name}-{}-{nanos}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    )
}

fn frame_text(mouth: &str) -> String {
    format!(
        "{{\"mouthOpen\":{mouth},\"mouthSmile\":0,\"headX\":0,\"headY\":0,\"headZ\":0,\"eyeX\":0,\"eyeY\":0,\"blink\":0,\"emotion\":\"neutral\",\"intensity\":0.5,\"expression\":\"\"}}"
    )
}

fn forwarding() -> (FrameHandler, mpsc::UnboundedReceiver<Vec<Json>>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (
        Arc::new(move |batch| {
            let _ = tx.send(batch);
        }),
        rx,
    )
}

/// Publishes the frame until a batch holding it reaches `rx`: a read that has not yet begun at `$` misses an entry, and the port
/// announces nothing when it is reading.
async fn until_delivered(
    redis: &mut Resp,
    key: &str,
    mouth: &str,
    rx: &mut mpsc::UnboundedReceiver<Vec<Json>>,
) -> Vec<Json> {
    tokio::time::timeout(LIMIT, async {
        loop {
            redis
                .run(&["XADD", key, "*", "ts", "1", "data", &frame_text(mouth)])
                .await;
            if let Ok(Some(batch)) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
            {
                return batch;
            }
        }
    })
    .await
    .expect("a frame reached the handler")
}

// @spec DSRV-WS-013
#[tokio::test]
async fn a_call_reads_the_prefixed_stream_into_its_handler_and_each_call_has_a_reader_of_its_own() {
    let Some((mut redis, url)) = Resp::connect("tail").await else {
        return;
    };
    let prefix = unique_prefix("tail");
    let key = stream_name(&prefix);
    let (check_url, check_prefix, check_key) = (url.clone(), prefix.clone(), key.clone());
    // The body runs as a task so that a failed assertion still reaches the cleanup below.
    let body = tokio::spawn(async move {
        let mut redis = Resp::connect("tail").await.unwrap().0;
        let bus = RedisBus::new(&check_url, &check_prefix);
        let (h1, mut rx1) = forwarding();
        let stop1 = bus.tail_avatar_frames(h1);
        let first = until_delivered(&mut redis, &check_key, "0.25", &mut rx1).await;
        assert_eq!(first[0].stringify(), frame_text("0.25"));
        stop1();
        stop1();
        // Whatever the first reader had in flight is delivered or dropped by now: a call of its own starts a reader of its own.
        let (h2, mut rx2) = forwarding();
        let stop2 = bus.tail_avatar_frames(h2);
        while rx1.try_recv().is_ok() {}
        let second = until_delivered(&mut redis, &check_key, "0.75", &mut rx2).await;
        assert_eq!(second[0].stringify(), frame_text("0.75"));
        assert!(
            rx1.try_recv().is_err(),
            "the stopped call's handler hears nothing more"
        );
        stop2();
        bus.close().await;
    });
    let outcome = body.await;
    redis.run(&["DEL", &key]).await;
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}

// The tail's log lines go to the dispatcher in force when the bus was made, whoever calls `tail_avatar_frames` (no Redis is
// reached: nothing listens at port 1).
// @spec DSRV-WS-013
#[tokio::test]
async fn a_tails_log_lines_go_to_the_bus_dispatcher_not_the_callers() {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let bus = tracing::dispatcher::with_default(&dispatch, || {
        RedisBus::new("redis://127.0.0.1:1", "dsrvtest-log")
    });
    let (handler, _rx) = forwarding();
    // Called with no dispatcher of its own in force.
    let stop = bus.tail_avatar_frames(handler);
    tokio::time::timeout(LIMIT, async {
        while !out
            .entries()
            .iter()
            .any(|e| e["msg"] == "tailAvatarFrames read failed")
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the failed read was logged to the bus's dispatcher");
    stop();
    bus.close().await;
}
