//! The real source of the relay's frames below the port: the read loop over a scripted reader, so that its reads, its decoding, its
//! batches, its retry and its stop are judged without Redis. Ported from `packages/bus/test/avatar-frames.test.ts` and
//! `native-loops.test.ts` (DSRV-WS-013, DSRV-WS-020 to -028).
mod common;
use cohost_bus::BusError;
use cohost_bus::transport::StreamEntry;
use cohost_dashboard::avatar_frames::{FrameReader, decode_entry, tail};
use cohost_dashboard::bus::{BoxFut, FrameHandler};
use cohost_dashboard::events::Json;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

/// A wait on the paused clock that a loop which does not do what it should turns into a failure instead of a hang.
const LIMIT: Duration = Duration::from_secs(3600);

async fn ended(task: tokio::task::JoinHandle<()>) {
    tokio::time::timeout(LIMIT, task)
        .await
        .expect("the loop ended")
        .unwrap();
}

enum Outcome {
    Entries(Vec<StreamEntry>),
    Timeout,
    Fail(BusError),
}

struct Step {
    /// How long the read takes on the (paused) clock before it answers.
    delay_ms: u64,
    outcome: Outcome,
}

fn step(outcome: Outcome) -> Step {
    Step {
        delay_ms: 0,
        outcome,
    }
}

fn slow(delay_ms: u64, outcome: Outcome) -> Step {
    Step { delay_ms, outcome }
}

#[derive(Clone, Debug, PartialEq)]
struct Call {
    from: String,
    count: usize,
    block_ms: u64,
    at: Instant,
}

/// A reader that answers the steps of its script in order, then waits until it is closed.
struct Scripted {
    steps: Mutex<VecDeque<Step>>,
    calls: Mutex<Vec<Call>>,
    count: watch::Sender<usize>,
    closes: Mutex<usize>,
    closed: AtomicBool,
    closed_signal: watch::Sender<bool>,
    /// Run once, in the read that answers next, just before it answers: what a stop from another thread does while the loop is
    /// mid-poll.
    before_answer: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Scripted {
    fn new(steps: Vec<Step>) -> Arc<Scripted> {
        Arc::new(Scripted {
            steps: Mutex::new(steps.into()),
            calls: Mutex::new(Vec::new()),
            count: watch::channel(0).0,
            closes: Mutex::new(0),
            closed: AtomicBool::new(false),
            closed_signal: watch::channel(false).0,
            before_answer: Mutex::new(None),
        })
    }

    fn before_next_answer(&self, f: impl FnOnce() + Send + 'static) {
        *self.before_answer.lock().unwrap() = Some(Box::new(f));
    }

    /// Resolves once the loop has made `n` reads.
    async fn reads(&self, n: usize) {
        let mut rx = self.count.subscribe();
        tokio::time::timeout(LIMIT, rx.wait_for(|c| *c >= n))
            .await
            .expect("the loop made the read")
            .unwrap();
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn froms(&self) -> Vec<String> {
        self.calls().into_iter().map(|c| c.from).collect()
    }

    /// The time between each read and the one before it.
    fn gaps(&self) -> Vec<u64> {
        let c = self.calls();
        c.windows(2)
            .map(|w| u64::try_from((w[1].at - w[0].at).as_millis()).unwrap())
            .collect()
    }

    fn closes(&self) -> usize {
        *self.closes.lock().unwrap()
    }
}

impl FrameReader for Scripted {
    fn read(
        &self,
        from_id: &str,
        count: usize,
        block_ms: u64,
    ) -> BoxFut<'_, Result<Option<Vec<StreamEntry>>, BusError>> {
        let from = from_id.to_string();
        Box::pin(async move {
            self.calls.lock().unwrap().push(Call {
                from,
                count,
                block_ms,
                at: Instant::now(),
            });
            self.count.send_modify(|c| *c += 1);
            let next = self.steps.lock().unwrap().pop_front();
            match next {
                Some(s) => {
                    if s.delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(s.delay_ms)).await;
                    }
                    if let Some(f) = self.before_answer.lock().unwrap().take() {
                        f();
                    }
                    match s.outcome {
                        Outcome::Entries(e) => Ok(Some(e)),
                        Outcome::Timeout => Ok(None),
                        Outcome::Fail(e) => Err(e),
                    }
                }
                None => {
                    let mut rx = self.closed_signal.subscribe();
                    let _ = rx.wait_for(|c| *c).await;
                    Err(BusError::closed())
                }
            }
        })
    }

    fn close(&self) {
        *self.closes.lock().unwrap() += 1;
        self.closed.store(true, Ordering::SeqCst);
        self.closed_signal.send_replace(true);
    }
}

fn bytes(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn frame_text(mouth: &str) -> String {
    format!(
        "{{\"mouthOpen\":{mouth},\"mouthSmile\":0,\"headX\":0,\"headY\":0,\"headZ\":0,\"eyeX\":0,\"eyeY\":0,\"blink\":0,\"emotion\":\"neutral\",\"intensity\":0.5,\"expression\":\"\"}}"
    )
}

fn entry(id: &str, data: &str) -> StreamEntry {
    StreamEntry {
        id: id.into(),
        fields: vec![(bytes("ts"), bytes("1")), (bytes("data"), bytes(data))],
    }
}

fn raw_entry(id: &str, fields: Vec<(Vec<u8>, Vec<u8>)>) -> StreamEntry {
    StreamEntry {
        id: id.into(),
        fields,
    }
}

type Batches = Arc<Mutex<Vec<Vec<Json>>>>;

fn collector() -> (FrameHandler, Batches) {
    let got: Batches = Arc::default();
    let sink = got.clone();
    (Arc::new(move |batch| sink.lock().unwrap().push(batch)), got)
}

fn texts(batches: &Batches) -> Vec<Vec<String>> {
    batches
        .lock()
        .unwrap()
        .iter()
        .map(|b| b.iter().map(Json::stringify).collect())
        .collect()
}

fn start(
    reader: &Arc<Scripted>,
    dispatch: tracing::Dispatch,
) -> (
    cohost_dashboard::bus::FrameStop,
    tokio::task::JoinHandle<()>,
    Batches,
) {
    let (stop, task, got, _port) = start_on_port(reader, dispatch);
    (stop, task, got)
}

/// `start` with the port's closed signal, which the test sets as `RedisBus::close` does.
fn start_on_port(
    reader: &Arc<Scripted>,
    dispatch: tracing::Dispatch,
) -> (
    cohost_dashboard::bus::FrameStop,
    tokio::task::JoinHandle<()>,
    Batches,
    watch::Sender<bool>,
) {
    let (handler, got) = collector();
    let (port, port_closed) = watch::channel(false);
    let (stop, task) = tail(
        reader.clone(),
        handler,
        &tokio::runtime::Handle::current(),
        dispatch,
        port_closed,
    );
    (stop, task, got, port)
}

fn quiet() -> tracing::Dispatch {
    tracing::Dispatch::none()
}

/// The canonical text of a frame: the members in the order of `AvatarFrameSchema` (BUS-AVF-002).
fn canon(mouth: &str) -> String {
    frame_text(mouth)
}

// @spec DSRV-WS-013
#[tokio::test(start_paused = true)]
async fn a_read_is_xread_count_100_block_5000_from_the_end_then_from_the_last_entry_delivered() {
    let r = Scripted::new(vec![
        step(Outcome::Entries(vec![entry("1-0", &frame_text("0.1"))])),
        step(Outcome::Entries(vec![
            entry("2-0", &frame_text("0.2")),
            entry("3-0", &frame_text("0.3")),
        ])),
    ]);
    let (stop, _task, got) = start(&r, quiet());
    r.reads(3).await;
    let calls = r.calls();
    assert_eq!(
        calls
            .iter()
            .map(|c| (c.from.as_str(), c.count, c.block_ms))
            .collect::<Vec<_>>(),
        vec![("$", 100, 5000), ("1-0", 100, 5000), ("3-0", 100, 5000)]
    );
    assert_eq!(got.lock().unwrap().len(), 2);
    stop();
}

// @spec DSRV-WS-013
#[tokio::test(start_paused = true)]
async fn a_read_that_times_out_with_nothing_reads_again_from_the_same_place() {
    let r = Scripted::new(vec![
        step(Outcome::Entries(vec![entry("1-0", &frame_text("0.1"))])),
        step(Outcome::Timeout),
        step(Outcome::Timeout),
    ]);
    let (stop, _task, got) = start(&r, quiet());
    r.reads(4).await;
    assert_eq!(r.froms(), ["$", "1-0", "1-0", "1-0"]);
    assert_eq!(got.lock().unwrap().len(), 1, "a timeout calls no handler");
    stop();
}

// @spec DSRV-WS-022
#[tokio::test(start_paused = true)]
async fn one_read_is_one_batch_of_its_decoded_frames_in_stream_order_with_the_members_in_schema_order()
 {
    let shuffled = "{\"expression\":\"hi\",\"emotion\":\"happy\",\"intensity\":1,\"blink\":1,\"eyeY\":-1,\"eyeX\":1,\"headZ\":90,\"headY\":-90,\"headX\":1.5,\"mouthSmile\":0.25,\"mouthOpen\":0}";
    let r = Scripted::new(vec![step(Outcome::Entries(vec![
        entry("1-0", shuffled),
        entry("2-0", &frame_text("0.2")),
        entry("3-0", &frame_text("0.3")),
    ]))]);
    let (stop, _task, got) = start(&r, quiet());
    r.reads(2).await;
    assert_eq!(
        texts(&got),
        vec![vec![
            "{\"mouthOpen\":0,\"mouthSmile\":0.25,\"headX\":1.5,\"headY\":-90,\"headZ\":90,\"eyeX\":1,\"eyeY\":-1,\"blink\":1,\"emotion\":\"happy\",\"intensity\":1,\"expression\":\"hi\"}".to_string(),
            canon("0.2"),
            canon("0.3"),
        ]]
    );
    stop();
}

// @spec DSRV-WS-020
#[tokio::test(start_paused = true)]
async fn an_entry_that_does_not_decode_is_dropped_and_the_rest_of_its_read_is_delivered() {
    let mut odd = frame_text("0.9").into_bytes();
    // The expression holds a byte that is not UTF-8: a Node Buffer reads it as U+FFFD.
    let at = String::from_utf8(odd.clone())
        .unwrap()
        .find("\"expression\":\"")
        .unwrap()
        + 14;
    odd.insert(at, 0xff);
    let first_data_wins = vec![
        (bytes("data"), bytes(&frame_text("0.5"))),
        (bytes("data"), bytes("not json")),
    ];
    let first_data_bad = vec![
        (bytes("data"), bytes("not json")),
        (bytes("data"), bytes(&frame_text("0.5"))),
    ];
    let r = Scripted::new(vec![step(Outcome::Entries(vec![
        raw_entry("1-0", vec![(bytes("ts"), bytes("1"))]),
        raw_entry("2-0", vec![]),
        entry("3-0", "not json"),
        entry("4-0", &frame_text("2")),
        entry(
            "5-0",
            &frame_text("0.5").replace("\"expression\":\"\"", "\"expression\":\"\",\"extra\":1"),
        ),
        entry(
            "6-0",
            &frame_text("0.5").replace("\"neutral\"", "\"angry-ish\""),
        ),
        raw_entry("7-0", first_data_bad),
        raw_entry("8-0", first_data_wins),
        raw_entry("9-0", vec![(bytes("data"), odd)]),
        raw_entry("10-0", vec![(bytes("data"), vec![0xff, 0xfe])]),
        entry("11-0", &frame_text("0.7")),
    ]))]);
    let (stop, _task, got) = start(&r, quiet());
    r.reads(2).await;
    assert_eq!(
        texts(&got),
        vec![vec![
            canon("0.5"),
            canon("0.9").replace("\"expression\":\"\"", "\"expression\":\"\u{fffd}\""),
            canon("0.7"),
        ]]
    );
    assert_eq!(
        r.froms()[1],
        "11-0",
        "the position is the last frame delivered"
    );
    stop();
}

/// What `Buffer.toString("utf8")` makes of each byte sequence in a `data` field's expression, as a Node 24 process printed it: one U+FFFD
/// for each maximal invalid prefix, as `String::from_utf8_lossy` does, so the reader needs no conversion of its own.
// @spec DSRV-WS-020, DSRV-EVT-012
#[test]
fn a_data_field_that_is_not_utf_8_is_read_with_one_replacement_character_for_each_invalid_prefix_as_a_node_buffer_reads_it()
 {
    let at = frame_text("0.5").find("\"expression\":\"").unwrap() + 14;
    let cases: [(&[u8], &str); 11] = [
        (&[0xff], "\u{fffd}"),
        (&[0xc3], "\u{fffd}"),
        (&[0xe2, 0x82], "\u{fffd}"),
        (&[0xf0, 0x9f, 0x98], "\u{fffd}"),
        (&[0xc0, 0x80], "\u{fffd}\u{fffd}"),
        (&[0xed, 0xa0, 0x80], "\u{fffd}\u{fffd}\u{fffd}"),
        (
            &[0xf4, 0x90, 0x80, 0x80],
            "\u{fffd}\u{fffd}\u{fffd}\u{fffd}",
        ),
        (&[0xc3, 0x28], "\u{fffd}("),
        (&[0x80], "\u{fffd}"),
        (&[0xe2, 0x82, 0x41], "\u{fffd}A"),
        (&[0xf0, 0x9f, 0x98, 0x80], "\u{1f600}"),
    ];
    for (invalid, want) in cases {
        let mut data = frame_text("0.5").into_bytes();
        for (i, b) in invalid.iter().enumerate() {
            data.insert(at + i, *b);
        }
        let got = decode_entry(&raw_entry("1-0", vec![(bytes("data"), data)]))
            .map(|f| f.stringify())
            .unwrap_or_else(|| panic!("{invalid:02x?} was dropped"));
        assert_eq!(
            got,
            canon("0.5").replace("\"expression\":\"\"", &format!("\"expression\":\"{want}\"")),
            "{invalid:02x?}"
        );
    }
    // A byte that is not UTF-8 outside a string is not JSON once it is replaced, so the entry is dropped.
    let mut data = frame_text("0.5").into_bytes();
    data.insert(0, 0xff);
    assert!(decode_entry(&raw_entry("1-0", vec![(bytes("data"), data)])).is_none());
}

// @spec DSRV-WS-021
#[tokio::test(start_paused = true)]
async fn a_read_with_no_decoded_entry_reads_on_for_the_rest_of_its_block() {
    let r = Scripted::new(vec![
        slow(
            1200,
            Outcome::Entries(vec![entry("1-0", "nope"), entry("2-0", "{}")]),
        ),
        step(Outcome::Entries(vec![entry("3-0", &frame_text("0.3"))])),
    ]);
    let (stop, _task, got) = start(&r, quiet());
    r.reads(3).await;
    let calls = r.calls();
    assert_eq!((calls[0].from.as_str(), calls[0].block_ms), ("$", 5000));
    assert_eq!(
        (calls[1].from.as_str(), calls[1].count, calls[1].block_ms),
        ("2-0", 100, 3800),
        "from the id after the last entry read, for the time that is left"
    );
    assert_eq!(calls[2].from, "3-0");
    assert_eq!(texts(&got), vec![vec![canon("0.3")]]);
    stop();
}

// @spec DSRV-WS-021
#[tokio::test(start_paused = true)]
async fn a_block_that_ends_after_entries_that_did_not_decode_delivers_nothing_and_reads_from_the_last_delivered_id()
 {
    let r = Scripted::new(vec![
        step(Outcome::Entries(vec![entry("1-0", &frame_text("0.1"))])),
        slow(5000, Outcome::Entries(vec![entry("2-0", "nope")])),
        slow(5000, Outcome::Entries(vec![entry("3-0", "nope")])),
    ]);
    let (stop, _task, got) = start(&r, quiet());
    r.reads(4).await;
    let calls = r.calls();
    assert_eq!(
        calls
            .iter()
            .map(|c| (c.from.as_str(), c.block_ms))
            .collect::<Vec<_>>(),
        vec![("$", 5000), ("1-0", 5000), ("1-0", 5000), ("1-0", 5000)]
    );
    assert_eq!(got.lock().unwrap().len(), 1);
    stop();
}

// @spec DSRV-WS-023
#[tokio::test(start_paused = true)]
async fn a_failed_read_logs_one_warning_waits_the_doubling_delay_and_reads_again_from_the_end() {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let down = || BusError::connection("connect ECONNREFUSED 127.0.0.1:1");
    let r = Scripted::new(vec![
        step(Outcome::Entries(vec![entry("1-0", &frame_text("0.1"))])),
        step(Outcome::Fail(down())),
        step(Outcome::Fail(down())),
        step(Outcome::Fail(down())),
        step(Outcome::Entries(vec![entry("2-0", &frame_text("0.2"))])),
        step(Outcome::Fail(down())),
    ]);
    let (stop, _task, got) = start(&r, dispatch);
    r.reads(7).await;
    assert_eq!(r.froms(), ["$", "1-0", "$", "$", "$", "2-0", "$"]);
    assert_eq!(
        r.gaps(),
        vec![0, 250, 500, 1000, 0, 250],
        "the delay doubles with each failure and starts over after a read that completed"
    );
    assert_eq!(got.lock().unwrap().len(), 2);
    let warns: Vec<_> = out
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "tailAvatarFrames read failed")
        .collect();
    assert_eq!(warns.len(), 4, "one line for each failure");
    assert!(warns.iter().all(|w| w["level"] == 40));
    assert_eq!(
        warns
            .iter()
            .map(|w| (
                w["failures"].as_u64().unwrap(),
                w["delayMs"].as_u64().unwrap()
            ))
            .collect::<Vec<_>>(),
        vec![(1, 250), (2, 500), (3, 1000), (1, 250)]
    );
    assert!(warns[0]["err"].as_str().unwrap().contains("ECONNREFUSED"));
    stop();
}

// @spec DSRV-WS-023
#[tokio::test(start_paused = true)]
async fn the_retry_delay_stops_doubling_at_30_seconds() {
    let down = || BusError::connection("down");
    let r = Scripted::new((0..10).map(|_| step(Outcome::Fail(down()))).collect());
    let (stop, _task, _got) = start(&r, quiet());
    r.reads(11).await;
    assert_eq!(
        r.gaps(),
        vec![250, 500, 1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]
    );
    stop();
}

// @spec DSRV-WS-024
#[tokio::test(start_paused = true)]
async fn stop_ends_a_blocked_read_closes_the_reader_logs_nothing_and_does_nothing_the_second_time()
{
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let r = Scripted::new(vec![]);
    let (stop, task, got) = start(&r, dispatch);
    r.reads(1).await;
    stop();
    ended(task).await;
    stop();
    assert_eq!(r.closes(), 1);
    assert_eq!(r.calls().len(), 1);
    assert!(got.lock().unwrap().is_empty());
    assert!(
        out.entries().is_empty(),
        "the read that stop interrupted logs nothing"
    );
}

// @spec DSRV-WS-024
#[tokio::test(start_paused = true)]
async fn stop_ends_a_retry_wait_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let r = Scripted::new(vec![step(Outcome::Fail(BusError::connection("down")))]);
    let (stop, task, _got) = start(&r, dispatch);
    r.reads(1).await;
    // The failure is logged before the wait starts; the wait is what stop must cut short.
    let begun = Instant::now();
    while out.entries().is_empty() {
        tokio::task::yield_now().await;
    }
    stop();
    ended(task).await;
    assert_eq!(
        Instant::now() - begun,
        Duration::ZERO,
        "no wait of the 250 ms ran"
    );
    assert_eq!(r.calls().len(), 1);
    assert_eq!(r.closes(), 1);
}

// @spec DSRV-WS-024
#[tokio::test(start_paused = true)]
async fn a_read_that_fails_because_the_transport_closed_ends_the_loop_with_no_log_and_no_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let r = Scripted::new(vec![step(Outcome::Fail(BusError::closed()))]);
    let (_stop, task, _got) = start(&r, dispatch);
    ended(task).await;
    assert_eq!(r.calls().len(), 1);
    assert_eq!(r.closes(), 1, "the reader is closed when the loop ends");
    assert!(out.entries().is_empty());
}

// @spec DSRV-WS-024
#[tokio::test(start_paused = true)]
async fn the_port_closing_during_a_retry_wait_ends_the_loop_at_once_and_closes_the_reader() {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let down = || BusError::connection("down");
    // The backoff has reached its 30 s ceiling when the port closes.
    let r = Scripted::new((0..9).map(|_| step(Outcome::Fail(down()))).collect());
    let (_stop, task, _got, port) = start_on_port(&r, dispatch);
    r.reads(9).await;
    while out.entries().len() < 9 {
        tokio::task::yield_now().await;
    }
    let begun = Instant::now();
    port.send_replace(true);
    ended(task).await;
    assert_eq!(
        Instant::now() - begun,
        Duration::ZERO,
        "no part of the 30 s wait ran"
    );
    assert_eq!(r.calls().len(), 9);
    assert_eq!(r.closes(), 1, "the reader is released");
}

// @spec DSRV-WS-024
#[tokio::test(start_paused = true)]
async fn the_port_closing_during_a_blocked_read_ends_the_loop_closes_the_reader_and_logs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let r = Scripted::new(vec![]);
    let (_stop, task, got, port) = start_on_port(&r, dispatch);
    r.reads(1).await;
    port.send_replace(true);
    ended(task).await;
    assert_eq!(r.closes(), 1);
    assert!(got.lock().unwrap().is_empty());
    assert!(out.entries().is_empty());
}

// @spec DSRV-WS-024
#[tokio::test(start_paused = true)]
async fn a_loop_started_on_a_closed_port_makes_no_read_and_closes_its_reader() {
    let r = Scripted::new(vec![step(Outcome::Entries(vec![entry(
        "1-0",
        &frame_text("0.1"),
    )]))]);
    let (handler, got) = collector();
    let (_port, port_closed) = watch::channel(true);
    let (_stop, task) = tail(
        r.clone(),
        handler,
        &tokio::runtime::Handle::current(),
        quiet(),
        port_closed,
    );
    ended(task).await;
    assert!(r.calls().is_empty());
    assert_eq!(r.closes(), 1);
    assert!(got.lock().unwrap().is_empty());
}

/// A handler that panics on its first call and collects the batches of every other.
fn panicking_once() -> (FrameHandler, Batches) {
    let got: Batches = Arc::default();
    let sink = got.clone();
    let calls = Arc::new(Mutex::new(0usize));
    let handler: FrameHandler = Arc::new(move |batch| {
        let first = {
            let mut n = calls.lock().unwrap();
            *n += 1;
            *n == 1
        };
        assert!(!first, "the handler failed");
        sink.lock().unwrap().push(batch);
    });
    (handler, got)
}

// @spec DSRV-WS-025
#[tokio::test(start_paused = true)]
async fn a_handler_that_panics_is_logged_once_and_the_next_batch_is_still_delivered() {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let r = Scripted::new(vec![
        step(Outcome::Entries(vec![
            entry("1-0", &frame_text("0.1")),
            entry("2-0", &frame_text("0.2")),
        ])),
        step(Outcome::Entries(vec![entry("3-0", &frame_text("0.3"))])),
    ]);
    let (handler, got) = panicking_once();
    let (stop, task) = tail(
        r.clone(),
        handler,
        &tokio::runtime::Handle::current(),
        dispatch,
        watch::channel(false).1,
    );
    r.reads(3).await;
    assert_eq!(texts(&got), vec![vec![canon("0.3")]]);
    assert_eq!(r.froms(), ["$", "2-0", "3-0"], "the read went on");
    let lines: Vec<_> = out
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "handler failed")
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["level"], 50);
    assert_eq!(lines[0]["type"], "avatar-frames");
    assert_eq!(lines[0]["id"], "2-0", "the id of the batch's last entry");
    assert!(
        lines[0]["err"]
            .as_str()
            .unwrap()
            .contains("the handler failed")
    );
    stop();
    ended(task).await;
    assert_eq!(r.closes(), 1);
}

// @spec DSRV-WS-028
#[tokio::test(start_paused = true)]
async fn the_reader_is_closed_when_the_task_is_cut_short() {
    let r = Scripted::new(vec![]);
    let (_stop, task, _got) = start(&r, quiet());
    r.reads(1).await;
    task.abort();
    let _ = task.await;
    assert_eq!(r.closes(), 1, "the drop of the task closes the reader");
}

// @spec DSRV-WS-027
#[tokio::test(start_paused = true)]
async fn a_batch_a_read_returns_as_the_stop_is_called_is_not_delivered() {
    let r = Scripted::new(vec![step(Outcome::Entries(vec![entry(
        "1-0",
        &frame_text("0.1"),
    )]))]);
    let (stop, task, got) = start(&r, quiet());
    r.before_next_answer(move || stop());
    ended(task).await;
    assert!(
        got.lock().unwrap().is_empty(),
        "no frame arrives after the stop"
    );
    assert_eq!(r.closes(), 1);
}

// @spec DSRV-WS-027
#[tokio::test(start_paused = true)]
async fn a_batch_a_read_returns_as_the_port_closes_is_not_delivered() {
    let r = Scripted::new(vec![step(Outcome::Entries(vec![entry(
        "1-0",
        &frame_text("0.1"),
    )]))]);
    let (_stop, task, got, port) = start_on_port(&r, quiet());
    r.before_next_answer(move || {
        port.send_replace(true);
    });
    ended(task).await;
    assert!(got.lock().unwrap().is_empty());
    assert_eq!(r.closes(), 1);
}

// @spec DSRV-EVT-012, DSRV-RTE-111
#[test]
fn every_entry_of_the_corpus_is_kept_or_dropped_and_returned_as_the_text_decode_avatar_frame_gave()
{
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/frames-cases.json");
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the golden file"))
            .expect("it is JSON");
    let cases = golden["cases"].as_array().expect("cases");
    let kept = cases.iter().filter(|c| !c[1].is_null()).count();
    assert!(cases.len() > 1000, "the corpus is {} cases", cases.len());
    assert!(
        kept > 300 && kept < cases.len(),
        "{kept} of them are valid frames"
    );
    let mut bad = Vec::new();
    for case in cases {
        let (text, want) = (case[0].as_str().unwrap(), case[1].as_str());
        let got = decode_entry(&entry("1-0", text)).map(|f| f.stringify());
        if got.as_deref() != want {
            let shown: String = text.chars().take(160).collect();
            bad.push(format!("{shown:?}\n  zod: {want:?}\n  crate: {got:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} cases differ from zod; the first:\n{}",
        bad.len(),
        cases.len(),
        bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}
