//! The per-service rows a build's events add up to (CTRL-STACK-022 to 024, 040, 045 to 048, 054). Ported from the `BuildProgress` cases of
//! `build-progress.test.ts`, against the Compose 5.6.1 output captured in `tests/fixtures/compose-json/`.
use cohost_control::build_events::{BuildEvent, SolveLog, SolveVertex, decode_build_line};
use cohost_control::build_progress::{
    BuildFailure, BuildProgress, BuildRow, BuildRowState, container_service,
};
use cohost_control::exec::OutputStream;

const T0: &str = "2026-11-28T10:00:00.000Z";
const T1: &str = "2026-11-28T10:00:01.500Z";

fn fixture(name: &str, stream: OutputStream) -> Vec<BuildEvent> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/compose-json");
    let ext = if stream == OutputStream::Stdout {
        "stdout"
    } else {
        "stderr"
    };
    let body = std::fs::read_to_string(dir.join(format!("{name}.{ext}.ndjson"))).unwrap();
    body.split('\n')
        .filter_map(|l| decode_build_line(l, stream))
        .collect()
}

fn feed(p: &mut BuildProgress, events: &[BuildEvent]) {
    for e in events {
        p.push(e);
    }
}

#[derive(Default, Clone)]
struct V {
    started: bool,
    completed: bool,
    cached: bool,
    error: Option<&'static str>,
}

fn vtx(digest: &str, name: &str, v: V) -> BuildEvent {
    BuildEvent::Solve {
        vertexes: vec![SolveVertex {
            digest: digest.into(),
            name: name.into(),
            started: v.started.then(|| T0.to_string()),
            completed: v.completed.then(|| T1.to_string()),
            cached: v.cached,
            error: v.error.map(String::from),
            ..Default::default()
        }],
        statuses: vec![],
        logs: vec![],
        warnings: vec![],
    }
}

const STARTED: V = V {
    started: true,
    completed: false,
    cached: false,
    error: None,
};

fn done() -> V {
    V {
        started: true,
        completed: true,
        ..Default::default()
    }
}

fn log(digest: &str, text: &str) -> BuildEvent {
    BuildEvent::Solve {
        vertexes: vec![],
        statuses: vec![],
        logs: vec![SolveLog {
            vertex: digest.into(),
            stream: 1.0,
            text: text.into(),
            timestamp: None,
        }],
        warnings: vec![],
    }
}

fn compose(id: &str, status: &str, text: &str) -> BuildEvent {
    BuildEvent::Compose {
        id: id.into(),
        status: status.into(),
        text: text.into(),
        parent: None,
        details: None,
        current: None,
        total: None,
        percent: None,
    }
}

fn image(name: &str, text: &str) -> BuildEvent {
    compose(
        &format!("Image {name}"),
        if text == "Built" { "Done" } else { "Working" },
        text,
    )
}

fn container(name: &str) -> BuildEvent {
    compose(&format!("Container {name}"), "Done", "Started")
}

fn row(
    service: &str,
    state: BuildRowState,
    step: Option<(usize, usize)>,
    total: usize,
    done: usize,
    cached: usize,
    current: Option<&str>,
) -> BuildRow {
    BuildRow {
        service: service.into(),
        state,
        step: step.map(|s| s.0),
        of: step.map(|s| s.1),
        total,
        done,
        cached,
        current: current.map(String::from),
        downloaded: None,
        size: None,
        detail: None,
    }
}

fn pairs(p: &BuildProgress) -> Vec<(String, &'static str)> {
    p.rows()
        .iter()
        .map(|r| (r.service.clone(), r.state.as_str()))
        .collect()
}

fn pr(items: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
    items.iter().map(|(s, st)| (s.to_string(), *st)).collect()
}

fn services(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

// ---- single-target runs

// @spec CTRL-STACK-040
#[test]
fn single_target_steps_belong_to_the_service_of_the_image_compose_reports_building() {
    let out = fixture("single-ok", OutputStream::Stdout);
    let err = fixture("single-ok", OutputStream::Stderr);
    let mut p = BuildProgress::new(services(&["ok", "two", "models"]));
    feed(&mut p, &err[..1]);
    feed(&mut p, &out);
    assert_eq!(
        p.rows(),
        vec![row(
            "ok",
            BuildRowState::Built,
            Some((3, 3)),
            3,
            3,
            0,
            Some("RUN echo done")
        )]
    );
    assert_eq!(p.failure(), None);
}

// @spec CTRL-STACK-040
#[test]
fn single_target_steps_that_arrive_before_the_image_event_are_attributed_once_it_arrives() {
    let out = fixture("single-ok", OutputStream::Stdout);
    let err = fixture("single-ok", OutputStream::Stderr);
    let mut p = BuildProgress::new(services(&["ok"]));
    feed(&mut p, &out);
    assert_eq!(p.rows(), vec![]);
    p.push(&err[0]);
    assert_eq!(
        p.rows(),
        vec![row(
            "ok",
            BuildRowState::Built,
            Some((3, 3)),
            3,
            3,
            0,
            Some("RUN echo done")
        )]
    );
}

// @spec CTRL-STACK-040
#[test]
fn single_target_an_image_of_no_known_service_is_a_row_under_its_name_without_the_tag() {
    let mut p = BuildProgress::new(services(&["redis"]));
    p.push(&image("cohostfx-ok:latest", "Building"));
    feed(&mut p, &fixture("single-ok", OutputStream::Stdout));
    assert_eq!(
        p.rows()
            .iter()
            .map(|r| r.service.as_str())
            .collect::<Vec<_>>(),
        ["cohostfx-ok"]
    );
}

// @spec CTRL-STACK-040
#[test]
fn single_target_the_image_loses_its_prefix_and_tag_the_longest_suffix_wins_and_a_later_image_keeps_the_attribution()
 {
    let mut p = BuildProgress::new(services(&["tts", "tts-pocket", "pocket"]));
    p.push(&image(
        "docker.io/library/cohost-tts-pocket:4.0.1",
        "Building",
    ));
    p.push(&vtx("sha256:1", "[1/2] FROM x", STARTED));
    p.push(&image("cohost-tts", "Building"));
    p.push(&vtx("sha256:2", "[2/2] RUN y", STARTED));
    assert_eq!(
        p.rows()
            .iter()
            .map(|r| (r.service.as_str(), r.total))
            .collect::<Vec<_>>(),
        [("tts-pocket", 2)]
    );
}

// ---- multi-target runs

// @spec CTRL-STACK-022, CTRL-STACK-045, CTRL-STACK-046
#[test]
fn multi_target_one_row_per_service_in_first_appearance_order_with_step_counts_summed_over_stages()
{
    let mut p = BuildProgress::new(services(&["ok", "two"]));
    feed(&mut p, &fixture("two-services", OutputStream::Stdout));
    assert_eq!(
        p.rows(),
        vec![
            row(
                "two",
                BuildRowState::Built,
                Some((1, 1)),
                3,
                3,
                1,
                Some("RUN echo final")
            ),
            // buildx names the busybox stage both services share `[ok base 1/2]`: it is counted for ok, whose own steps never reach that total.
            row(
                "ok",
                BuildRowState::Building,
                Some((3, 3)),
                5,
                3,
                3,
                Some("RUN echo done")
            ),
        ]
    );
}

// @spec CTRL-STACK-048
#[test]
fn multi_target_composes_image_built_event_marks_that_services_row_built() {
    let mut p = BuildProgress::new(services(&["ok", "two"]));
    feed(&mut p, &fixture("two-services", OutputStream::Stdout));
    feed(&mut p, &fixture("two-services", OutputStream::Stderr));
    assert_eq!(pairs(&p), pr(&[("two", "built"), ("ok", "built")]));
}

// @spec CTRL-STACK-022
#[test]
fn multi_target_the_first_word_in_the_brackets_is_the_service_and_rows_are_never_removed() {
    let mut p = BuildProgress::new(vec![]);
    p.push(&vtx(
        "sha256:0",
        "[internal] load local bake definitions",
        STARTED,
    ));
    p.push(&vtx(
        "sha256:1",
        "[voice internal] load build definition from Dockerfile",
        STARTED,
    ));
    p.push(&vtx("sha256:2", "[chat] exporting to image", STARTED));
    p.push(&vtx("sha256:3", "[voice base 1/2] FROM cuda", STARTED));
    p.push(&vtx(
        "sha256:4",
        "exporting to image",
        V {
            started: true,
            completed: true,
            error: Some("boom"),
            ..Default::default()
        },
    ));
    p.push(&vtx(
        "sha256:5",
        &format!("[eyes 3/8] RUN pip install {}", "x".repeat(200)),
        STARTED,
    ));
    let rows = p.rows();
    assert_eq!(
        rows.iter().map(|r| r.service.as_str()).collect::<Vec<_>>(),
        ["voice", "chat", "eyes"]
    );
    assert!(
        rows.iter().all(|r| r.state == BuildRowState::Building),
        "the error belongs to no service"
    );
    assert_eq!(rows[2].current.as_ref().unwrap().chars().count(), 120);
    assert_eq!(
        (rows[0].step, rows[0].of, rows[0].total),
        (Some(1), Some(2), 2)
    );
    assert_eq!(p.failure().unwrap().service, None);
}

// @spec CTRL-STACK-045
#[test]
fn numbered_steps_the_row_shows_the_step_whose_first_started_record_arrived_most_recently() {
    let mut p = BuildProgress::new(vec![]);
    p.push(&vtx(
        "sha256:i",
        "[eyes internal] load build definition",
        STARTED,
    ));
    p.push(&vtx("sha256:a", "[eyes 2/5] RUN make", STARTED));
    p.push(&vtx("sha256:b", "[eyes 3/5] RUN make install", STARTED));
    p.push(&vtx("sha256:a", "[eyes 2/5] RUN make", done()));
    let r = &p.rows()[0];
    assert_eq!(
        (r.step, r.current.as_deref(), r.done),
        (Some(3), Some("RUN make install"), 1)
    );
}

// @spec CTRL-STACK-046, CTRL-STACK-047
#[test]
fn numbered_steps_all_done_and_cached_is_cached_a_new_step_returns_to_building_and_a_failed_row_stays_failed()
 {
    let mut p = BuildProgress::new(vec![]);
    p.push(&vtx("sha256:i", "[chat internal] load", STARTED));
    p.push(&vtx(
        "sha256:a",
        "[chat 1/2] FROM node",
        V {
            cached: true,
            ..done()
        },
    ));
    p.push(&vtx("sha256:b", "[chat 2/2] COPY .", done()));
    p.push(&vtx(
        "sha256:b",
        "[chat 2/2] COPY .",
        V {
            cached: true,
            ..done()
        },
    )); // counted once; cached by any record
    let r = &p.rows()[0];
    assert_eq!((r.state, r.done, r.cached), (BuildRowState::Cached, 2, 2));
    p.push(&vtx("sha256:c", "[chat final 1/1] RUN build", STARTED));
    assert_eq!(p.rows()[0].state, BuildRowState::Building);
    p.push(&vtx(
        "sha256:c",
        "[chat final 1/1] RUN build",
        V {
            error: Some("exit 1"),
            ..done()
        },
    ));
    assert_eq!(p.rows()[0].state, BuildRowState::Failed);
    p.push(&image("cohost-chat", "Built"));
    p.push(&container("cohost-chat-1"));
    p.push(&vtx("sha256:d", "[chat final2 1/1] RUN x", done()));
    assert_eq!(p.rows()[0].state, BuildRowState::Failed);
}

// ---- failure

// @spec CTRL-STACK-023, CTRL-STACK-047
#[test]
fn failure_the_failing_steps_service_its_last_output_lines_and_the_error() {
    let out = fixture("single-fail", OutputStream::Stdout);
    let err = fixture("single-fail", OutputStream::Stderr);
    let mut p = BuildProgress::new(services(&["bad"]));
    feed(&mut p, &err[..1]);
    feed(&mut p, &out);
    feed(&mut p, &err[1..]);
    assert_eq!(
        p.failure(),
        Some(BuildFailure {
            service: Some("bad".into()),
            lines: vec!["about to fail".into(), "ERROR: process \"/bin/sh -c echo about to fail && exit 3\" did not complete successfully: exit code: 3".into()],
        })
    );
    assert_eq!(pairs(&p), pr(&[("bad", "failed")]));
    let mut none = BuildProgress::new(services(&["bad"]));
    feed(&mut none, &out);
    assert_eq!(
        none.failure().unwrap().service,
        None,
        "with no image named, the step belongs to no service"
    );
}

// @spec CTRL-STACK-023
#[test]
fn failure_the_last_10_output_lines_as_plain_text_and_a_later_error_does_not_replace_it() {
    let mut p = BuildProgress::new(vec![]);
    p.push(&vtx("sha256:i", "[voice internal] load", STARTED));
    p.push(&vtx("sha256:a", "[voice 2/4] RUN pip install", STARTED));
    let many: String = (0..14)
        .map(|i| format!("\u{1b}[31mline {i}\u{1b}[0m\u{1b}]8;;http://x\u{7}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    p.push(&log("sha256:a", &many));
    p.push(&log("sha256:a", "progress 10%\rprogress 100%\u{1b}[K\n"));
    p.push(&vtx(
        "sha256:a",
        "[voice 2/4] RUN pip install",
        V {
            error: Some("exit code: 1"),
            ..done()
        },
    ));
    p.push(&vtx(
        "sha256:b",
        "[voice 3/4] RUN other",
        V {
            error: Some("later"),
            ..done()
        },
    ));
    let mut want: Vec<String> = (0..9).map(|i| format!("line {}", i + 5)).collect();
    want.push("progress 100%".into());
    want.push("ERROR: exit code: 1".into());
    assert_eq!(
        p.failure(),
        Some(BuildFailure {
            service: Some("voice".into()),
            lines: want
        })
    );
}

// @spec CTRL-STACK-023
#[test]
fn failure_a_partial_last_line_of_output_is_included() {
    let mut p = BuildProgress::new(vec![]);
    p.push(&vtx("sha256:i", "[voice internal] load", STARTED));
    p.push(&vtx("sha256:a", "[voice 1/1] RUN x", STARTED));
    p.push(&log("sha256:a", "complete\npartial no newline"));
    p.push(&vtx(
        "sha256:a",
        "[voice 1/1] RUN x",
        V {
            error: Some("boom"),
            ..done()
        },
    ));
    assert_eq!(
        p.failure().unwrap().lines,
        ["complete", "partial no newline", "ERROR: boom"]
    );
}

// ---- containers

// @spec CTRL-STACK-024
#[test]
fn containers_are_touched_in_first_seen_order_resolved_to_services_and_end_every_build_still_running()
 {
    let known = services(&["redis", "voice", "connector-discord", "discord"]);
    let mut p = BuildProgress::new(known.clone());
    p.push(&vtx("sha256:i", "[voice internal] load", STARTED));
    p.push(&vtx("sha256:a", "[voice 2/5] RUN make", STARTED));
    p.push(&container("cohost-redis-1"));
    p.push(&container("cohost-connector-discord-12"));
    p.push(&container("cohost-redis-1"));
    assert_eq!(
        p.touched(),
        ["cohost-redis-1", "cohost-connector-discord-12"]
    );
    assert_eq!(p.touched_services(), ["redis", "connector-discord"]);
    assert_eq!(p.rows()[0].state, BuildRowState::Built);
    assert_eq!(
        p.rows()
            .iter()
            .map(|r| r.service.as_str())
            .collect::<Vec<_>>(),
        ["voice", "redis", "connector-discord"],
        "a container of a service with no row adds one"
    );
    let mut ok = BuildProgress::new(services(&["ok"]));
    feed(&mut ok, &fixture("single-ok", OutputStream::Stderr));
    assert_eq!(ok.touched(), ["cohostfx-ok-1"]);
    assert_eq!(
        container_service("cohost-redis-1", &services(&["redis", "cortex"])),
        Some("redis".to_string())
    );
    assert_eq!(
        container_service("redis", &services(&["redis"])),
        Some("redis".to_string())
    );
    assert_eq!(
        container_service("cohost-other-1", &services(&["redis"])),
        None
    );
}

// ---- pulled images

fn pulled() -> Vec<BuildEvent> {
    fixture("pull-two", OutputStream::Stderr)
}

// @spec CTRL-STACK-054
#[test]
fn pull_each_image_compose_pulls_is_a_pulling_row_from_its_pulling_event() {
    let mut p = BuildProgress::new(services(&["redis"]));
    let evs = pulled();
    p.push(&evs[0]);
    p.push(&evs[1]);
    assert_eq!(
        pairs(&p),
        pr(&[("busybox", "pulling"), ("alpine", "pulling")])
    );
}

// @spec CTRL-STACK-054
#[test]
fn pull_layer_events_sum_to_downloaded_and_size_over_the_layers_whose_size_is_known() {
    let mut p = BuildProgress::new(services(&["redis"]));
    let evs = pulled();
    let midway = evs.iter().position(|e| matches!(e, BuildEvent::Compose { text, current: Some(c), .. } if text == "Downloading" && *c == 3_145_728.0)).unwrap();
    feed(&mut p, &evs[..=midway]);
    let rows = p.rows();
    let alpine = rows.iter().find(|r| r.service == "alpine").unwrap();
    assert_eq!(
        (
            alpine.state,
            alpine.current.as_deref(),
            alpine.downloaded,
            alpine.size
        ),
        (
            BuildRowState::Pulling,
            Some("Downloading"),
            Some(5096.0 + 3_145_728.0),
            Some(5096.0 + 3_419_815.0)
        )
    );
    let busybox = rows.iter().find(|r| r.service == "busybox").unwrap();
    assert_eq!(
        (busybox.state, busybox.downloaded, busybox.size),
        (BuildRowState::Pulled, None, None),
        "busybox's layers never said their size: no amounts"
    );
    feed(&mut p, &evs[midway + 1..]);
    let rows = p.rows();
    let done = rows.iter().find(|r| r.service == "alpine").unwrap();
    assert_eq!(
        (done.state, done.downloaded, done.size),
        (
            BuildRowState::Pulled,
            Some(5096.0 + 3_419_815.0),
            Some(5096.0 + 3_419_815.0)
        )
    );
}

// @spec CTRL-STACK-054
#[test]
fn pull_the_image_resolves_to_a_known_service_an_existing_row_is_kept_and_an_error_status_fails_the_row()
 {
    let mut p = BuildProgress::new(services(&["tts-pocket", "redis"]));
    p.push(&compose(
        "Image docker.io/library/cohost-tts-pocket:4.0.1",
        "Working",
        "Pulling",
    ));
    p.push(&compose("Image redis:8.10.3-alpine", "Working", "Pulling"));
    p.push(&compose("Image redis:8.10.3-alpine", "Error", "Error"));
    p.push(&compose("Image redis:8.10.3-alpine", "Done", "Pulled"));
    assert_eq!(
        pairs(&p),
        pr(&[("tts-pocket", "pulling"), ("redis", "failed")])
    );
}

// @spec CTRL-STACK-024, CTRL-STACK-054
#[test]
fn pull_the_first_container_event_marks_a_row_still_pulling_pulled() {
    let mut p = BuildProgress::new(services(&["redis", "voice"]));
    p.push(&compose("Image redis:8.10.3-alpine", "Working", "Pulling"));
    p.push(&container("cohost-voice-1"));
    assert_eq!(pairs(&p), pr(&[("redis", "pulled"), ("voice", "started")]));
}

// ---- container lifecycle

// @spec CTRL-STACK-024
#[test]
fn lifecycle_a_service_with_no_build_or_pull_gets_its_row_from_its_first_container_event() {
    let mut p = BuildProgress::new(services(&["redis", "app"]));
    let mut seen: Vec<&'static str> = Vec::new();
    for e in fixture("dry-up", OutputStream::Stderr) {
        p.push(&e);
        if let Some(r) = p.rows().iter().find(|r| r.service == "redis")
            && seen.last() != Some(&r.state.as_str())
        {
            seen.push(r.state.as_str());
        }
    }
    assert_eq!(
        seen,
        [
            "creating", "created", "starting", "started", "waiting", "healthy"
        ]
    );
    assert_eq!(
        pairs(&p),
        pr(&[("redis", "healthy"), ("app", "started")]),
        "rows in first-seen order; networks make none"
    );
    assert_eq!(p.rows()[0].step, None);
}

// @spec CTRL-STACK-024
#[test]
fn lifecycle_a_built_or_pulled_row_continues_through_its_containers_events() {
    let mut p = BuildProgress::new(services(&["voice", "redis"]));
    p.push(&vtx("sha256:i", "[voice internal] load", STARTED));
    p.push(&vtx("sha256:a", "[voice 1/1] RUN make", done()));
    p.push(&compose("Image redis:8.10.3-alpine", "Working", "Pulling"));
    p.push(&compose("Container cohost-voice-1", "Working", "Recreate"));
    assert_eq!(pairs(&p), pr(&[("voice", "creating"), ("redis", "pulled")]));
    p.push(&compose("Container cohost-voice-1", "Done", "Recreated"));
    p.push(&compose("Container cohost-redis-1", "Done", "Running"));
    assert_eq!(pairs(&p), pr(&[("voice", "created"), ("redis", "started")]));
    p.push(&compose("Container cohost-voice-1", "Working", "Stopping"));
    assert_eq!(
        pairs(&p),
        pr(&[("voice", "created"), ("redis", "started")]),
        "another text changes no row"
    );
}

// @spec CTRL-STACK-024, CTRL-STACK-039
#[test]
fn lifecycle_an_error_status_fails_the_row_with_composes_text_and_details() {
    let e = decode_build_line(r#"{"id":"Container cohost-chat-1","status":"Error","text":"dependency failed to start","details":"container cohost-redis-1 is unhealthy"}"#, OutputStream::Stderr).unwrap();
    let mut p = BuildProgress::new(services(&["chat"]));
    p.push(&e);
    let r = &p.rows()[0];
    assert_eq!(
        (r.state, r.detail.as_deref()),
        (
            BuildRowState::Failed,
            Some("dependency failed to start: container cohost-redis-1 is unhealthy")
        )
    );
    p.push(&compose("Container cohost-chat-1", "Done", "Started"));
    assert_eq!(p.rows()[0].state, BuildRowState::Failed);
    p.push(&compose("Container cohost-chat-1", "Error", "Error"));
    assert_eq!(
        p.rows()[0].detail.as_deref(),
        Some("dependency failed to start: container cohost-redis-1 is unhealthy"),
        "the first failure's text is kept"
    );
    p.push(&compose("Container stray-thing", "Working", "Creating"));
    assert_eq!(
        pairs(&p).last().unwrap(),
        &("stray-thing".to_string(), "creating")
    );
}

// @spec CTRL-STACK-022
#[test]
fn push_says_whether_a_row_the_failure_or_the_touched_containers_changed() {
    let mut p = BuildProgress::new(services(&["voice"]));
    assert!(
        !p.push(&BuildEvent::Text {
            stream: OutputStream::Stdout,
            line: "x".into()
        }),
        "a text line changes nothing"
    );
    assert!(
        !p.push(&log("sha256:a", "output only")),
        "output alone changes no row"
    );
    assert!(p.push(&vtx("sha256:i", "[voice internal] load", STARTED)));
    assert!(p.push(&vtx("sha256:a", "[voice 1/2] RUN x", STARTED)));
    assert!(
        !p.push(&vtx("sha256:a", "[voice 1/2] RUN x", STARTED)),
        "the same record again changes nothing"
    );
    assert!(p.push(&container("cohost-voice-1")));
    assert!(
        !p.push(&compose("Network n", "Working", "Creating")),
        "an event it does not recognise changes no row"
    );
}

// @spec CTRL-STACK-045
#[test]
fn absurd_step_counts_do_not_overflow_the_total() {
    let mut p = BuildProgress::new(vec![]);
    p.push(&vtx("sha256:i", "[x internal] load", STARTED));
    p.push(&vtx("sha256:a", "[x a 1/99999999999999999999]", STARTED));
    p.push(&vtx("sha256:b", "[x b 1/99999999999999999999]", STARTED));
    assert_eq!(p.rows()[0].total, usize::MAX);
}

// @spec CTRL-STACK-069
#[test]
fn a_pull_of_published_images_shows_one_row_per_image_under_its_service_digest_or_not_and_a_skip_changes_nothing()
 {
    let mut p = BuildProgress::new(services(&[
        "chat",
        "memory",
        "models",
        "consolidate",
        "redis",
    ]));
    let chat = "ghcr.io/codercoco-studios/cohost-chat:0.2.0@sha256:0123456789abcdef";
    let memory = "ghcr.io/codercoco-studios/cohost-memory:0.2.0";
    for e in [
        compose("Image redis:8.10.3-alpine", "Done", "Skipped"),
        image(chat, "Pulling"),
        image(memory, "Pulling"),
    ] {
        p.push(&e);
    }
    assert_eq!(pairs(&p), pr(&[("chat", "pulling"), ("memory", "pulling")]));
    let mut layer = compose("abc", "Working", "Downloading");
    if let BuildEvent::Compose {
        parent,
        current,
        total,
        ..
    } = &mut layer
    {
        *parent = Some(format!("Image {chat}"));
        *current = Some(10.0);
        *total = Some(40.0);
    }
    assert!(p.push(&layer));
    let r = &p.rows()[0];
    assert_eq!((r.downloaded, r.size), (Some(10.0), Some(40.0)));
    p.push(&compose(&format!("Image {chat}"), "Done", "Pulled"));
    assert_eq!(pairs(&p), pr(&[("chat", "pulled"), ("memory", "pulling")]));
}
