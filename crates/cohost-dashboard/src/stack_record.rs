//! The progress record of a launch, rebuild or restart-all (DASH-HOST-STACK-011 to -013, -017, -019, -020, -023, -024): the action's rows,
//! its build terminal and that terminal's headless screen, and its plain-text log. Pure but for the log line each plain line is written as;
//! the service owns the timers and the listeners.
use crate::build_log::PlainLog;
use crate::feed::StackLogBody;
use crate::terminal::BuildScreen;
use cohost_control::build_events::BuildEvent;
use cohost_control::build_progress::{BuildProgress, BuildRow, BuildRowState};
use cohost_control::build_terminal::{BuildTerminal, BuildTerminalOptions};
use cohost_control::stack::{ContainerStatus, RestartOutcome, StackActionKind};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

/// How often the record's build terminal is asked for a frame (DASH-HOST-STACK-019).
pub const FRAME_MS: u64 = 100;
/// The least time between two `stack-progress` pushes (DASH-HOST-FEED-013).
pub const PROGRESS_MS: u64 = 250;
/// The plain line a launch's or rebuild's `waiting` phase adds (DASH-HOST-STACK-023).
pub const WAITING_LINE: &str = "waiting for the containers to be ready";
const FAILURE_LINES: usize = 10;

/// The kinds that keep a progress record.
pub fn is_recorded(kind: StackActionKind) -> bool {
    matches!(
        kind,
        StackActionKind::Launch | StackActionKind::Rebuild | StackActionKind::Restart
    )
}

struct RestartRow {
    service: String,
    state: &'static str,
    detail: Option<String>,
}

struct Failure {
    service: Option<String>,
    lines: Vec<String>,
}

/// How an action ended, as the record takes it.
pub struct Ended<'a> {
    pub ok: bool,
    pub detail: Option<&'a str>,
    /// The containers of the result, when it carries them.
    pub services: Option<&'a [ContainerStatus]>,
    pub restarts: &'a [RestartOutcome],
}

pub struct Record {
    pub kind: StackActionKind,
    pub started_at: u64,
    pub running: bool,
    /// Set once the end sequence (DASH-HOST-STACK-024) has begun: no more output is taken.
    pub ending: bool,
    ok: Option<bool>,
    finished_at: Option<u64>,
    pub parser: Option<BuildProgress>,
    /// The containers of the action's result, once it has ended: the health its rows end on.
    ended: Option<Vec<ContainerStatus>>,
    restarts: Vec<RestartRow>,
    failure: Option<Failure>,
    terminal: BuildTerminal,
    screen: BuildScreen,
    log: Arc<Mutex<PlainLog>>,
    /// The number of the last delta written to `screen` (DASH-HOST-FEED-015).
    seq: u64,
    frames: Option<JoinHandle<()>>,
}

impl Drop for Record {
    fn drop(&mut self) {
        self.stop_frames();
    }
}

impl Record {
    // @spec DASH-HOST-STACK-011, DASH-HOST-STACK-012, DASH-HOST-STACK-019, DASH-HOST-STACK-020
    pub fn new(kind: StackActionKind, started_at: u64, parser: Option<BuildProgress>) -> Record {
        let log = Arc::new(Mutex::new(PlainLog::new()));
        let sink = log.clone();
        let terminal = BuildTerminal::new(BuildTerminalOptions {
            start: started_at as f64,
            on_plain: Some(Box::new(move |line: &str| {
                sink.lock().unwrap_or_else(|e| e.into_inner()).add(line);
                tracing::info!("{} | {}", kind.as_str(), line);
            })),
        });
        Record {
            kind,
            started_at,
            running: true,
            ending: false,
            ok: None,
            finished_at: None,
            parser,
            ended: None,
            restarts: Vec::new(),
            failure: None,
            terminal,
            screen: BuildScreen::new(),
            log,
            seq: 0,
            frames: None,
        }
    }

    pub fn set_frames(&mut self, task: JoinHandle<()>) {
        self.frames = Some(task);
    }

    fn stop_frames(&mut self) {
        if let Some(t) = self.frames.take() {
            t.abort();
        }
    }

    fn log(&self) -> std::sync::MutexGuard<'_, PlainLog> {
        self.log.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The number of plain lines the terminal has yielded, the dropped ones included.
    pub fn log_count(&self) -> u64 {
        self.log().count()
    }

    pub fn log_text(&self) -> String {
        self.log().text()
    }

    pub fn log_name(&self) -> String {
        format!("cohost-{}-{}.log", self.kind.as_str(), self.started_at)
    }

    /// One build event of a launch or rebuild: to the terminal and the parser; whether the parser's rows changed.
    pub fn push(&mut self, event: &BuildEvent) -> bool {
        self.terminal.push(event);
        self.parser.as_mut().is_some_and(|p| p.push(event))
    }

    /// One plain line of the dashboard's own.
    pub fn line(&mut self, text: &str) {
        self.terminal.line(text);
    }

    /// A restart-all's phase `restarting <id>`: the row being restarted is done and a row for `<id>` begins (DASH-HOST-STACK-013).
    pub fn restarting(&mut self, phase: &str, id: &str) {
        for row in &mut self.restarts {
            if row.state == "restarting" {
                row.state = "done";
            }
        }
        self.restarts.push(RestartRow {
            service: id.to_string(),
            state: "restarting",
            detail: None,
        });
        self.terminal.line(phase);
    }

    /// A frame of the terminal written to the screen, or none when it holds nothing new (DASH-HOST-STACK-019, DASH-HOST-FEED-015).
    pub fn frame(&mut self, now: u64) -> Option<StackLogBody> {
        let data = self.terminal.frame(now as f64);
        if data.is_empty() {
            return None;
        }
        self.seq += 1;
        self.screen.write(&data);
        Some(StackLogBody {
            run: self.started_at,
            seq: self.seq,
            reset: false,
            data,
        })
    }

    /// The screen as a `reset` message, holding every delta up to its `seq` (DASH-HOST-FEED-014).
    // @spec DASH-HOST-FEED-014
    pub fn snapshot(&mut self) -> StackLogBody {
        StackLogBody {
            run: self.started_at,
            seq: self.seq,
            reset: true,
            data: self.screen.serialise(),
        }
    }

    /// The end of the record's action, in the order of DASH-HOST-STACK-024: restart-all's per-unit outcomes and their lines; the failure; a
    /// launch's or rebuild's detail line; then the terminal's stream ended and its last frame written, which is returned.
    // @spec DASH-HOST-STACK-013, DASH-HOST-STACK-017, DASH-HOST-STACK-019, DASH-HOST-STACK-023, DASH-HOST-STACK-024
    pub fn end(
        &mut self,
        res: &Ended<'_>,
        status: &[ContainerStatus],
        now: u64,
    ) -> Option<StackLogBody> {
        self.ending = true;
        self.stop_frames();
        if self.kind == StackActionKind::Restart {
            for o in res.restarts {
                let at = match self.restarts.iter().position(|x| x.service == o.id) {
                    Some(i) => i,
                    None => {
                        self.restarts.push(RestartRow {
                            service: o.id.clone(),
                            state: "restarting",
                            detail: None,
                        });
                        self.restarts.len() - 1
                    }
                };
                let row = &mut self.restarts[at];
                row.state = if o.ok { "done" } else { "failed" };
                if !o.ok {
                    row.detail = Some(o.detail.clone().unwrap_or_else(|| "failed".into()));
                }
                let line = if o.ok {
                    format!("{} restarted", o.id)
                } else {
                    format!(
                        "{} failed: {}",
                        o.id,
                        o.detail.as_deref().unwrap_or("failed")
                    )
                };
                self.terminal.line(&line);
            }
            let failed = self.restarts.iter().find(|x| x.state == "failed");
            self.failure = match failed {
                Some(f) => Some(Failure {
                    service: Some(f.service.clone()),
                    lines: vec![f.detail.clone().unwrap_or_else(|| "failed".into())],
                }),
                None if !res.ok => Some(Failure {
                    service: None,
                    lines: vec![res.detail.unwrap_or("failed").to_string()],
                }),
                None => None,
            };
        } else {
            self.ended = Some(res.services.map_or_else(|| status.to_vec(), <[_]>::to_vec));
            if !res.ok {
                let built = self.log().tail(FAILURE_LINES);
                self.failure = Some(
                    match self.parser.as_ref().and_then(BuildProgress::failure) {
                        Some(f) => Failure {
                            service: f.service,
                            lines: f.lines,
                        },
                        None if !built.is_empty() => Failure {
                            service: None,
                            lines: built,
                        },
                        None => Failure {
                            service: None,
                            lines: vec![res.detail.unwrap_or("failed").to_string()],
                        },
                    },
                );
            }
            if let Some(d) = res.detail.filter(|d| !d.is_empty()) {
                self.terminal.line(d);
            }
        }
        self.terminal.finish(res.ok, now as f64);
        self.frame(now)
    }

    /// The action is over: its `ok` and finish time.
    pub fn finish(&mut self, ok: bool, now: u64) {
        self.running = false;
        self.ok = Some(ok);
        self.finished_at = Some(now);
    }

    fn health<'a>(&'a self, status: &'a [ContainerStatus]) -> HashMap<&'a str, Option<&'a str>> {
        self.ended
            .as_deref()
            .unwrap_or(status)
            .iter()
            .map(|c| (c.service.as_str(), c.health.as_deref()))
            .collect()
    }

    /// The rows as the page shows them (DASH-HOST-STACK-011): a build row's state settled by the health of its container, or the
    /// action's `ok` once it has ended.
    pub fn rows(&self, status: &[ContainerStatus]) -> Vec<Value> {
        match &self.parser {
            Some(p) => {
                let health = self.health(status);
                p.rows()
                    .into_iter()
                    .map(|b| shown_row(b, &health, self.ok))
                    .collect()
            }
            None => self
                .restarts
                .iter()
                .map(|r| {
                    let mut m = Map::new();
                    m.insert("service".into(), r.service.clone().into());
                    m.insert("state".into(), r.state.into());
                    if let Some(d) = &r.detail {
                        m.insert("detail".into(), d.clone().into());
                    }
                    Value::Object(m)
                })
                .collect(),
        }
    }

    /// The record as `stack-progress` carries it (DASH-HOST-FEED-013).
    pub fn progress(&self, status: &[ContainerStatus]) -> Value {
        let mut m = Map::new();
        m.insert("kind".into(), self.kind.as_str().into());
        m.insert("startedAt".into(), self.started_at.into());
        m.insert("running".into(), self.running.into());
        if let Some(ok) = self.ok {
            m.insert("ok".into(), ok.into());
        }
        if let Some(t) = self.finished_at {
            m.insert("finishedAt".into(), t.into());
        }
        m.insert("rows".into(), Value::Array(self.rows(status)));
        m.insert("logLines".into(), self.log_count().into());
        if let Some(f) = &self.failure {
            let mut o = Map::new();
            if let Some(s) = &f.service {
                o.insert("service".into(), s.clone().into());
            }
            o.insert("lines".into(), f.lines.clone().into());
            m.insert("failure".into(), Value::Object(o));
        }
        Value::Object(m)
    }
}

/// A JSON number as JavaScript prints one: a whole number as an integer.
fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

/// A build row as the record shows it (DASH-HOST-STACK-011): a started or waiting container takes its health from `health`; after an ok
/// action a row still building, pulling or starting reads built, pulled, or healthy or started.
// @spec DASH-HOST-STACK-011
fn shown_row(b: BuildRow, health: &HashMap<&str, Option<&str>>, ok: Option<bool>) -> Value {
    use BuildRowState::{
        Building, Built, Created, Creating, Failed, Healthy, Pulled, Pulling, Started, Starting,
        Waiting,
    };
    let h = health.get(b.service.as_str()).copied().flatten();
    let mut state = b.state;
    let mut unhealthy = false;
    if ok == Some(true) {
        state = match b.state {
            Building => Built,
            Pulling => Pulled,
            Creating | Created | Starting | Started | Waiting => {
                if h == Some("healthy") {
                    Healthy
                } else {
                    Started
                }
            }
            s => s,
        };
    } else if matches!(b.state, Started | Waiting) {
        match h {
            Some("healthy") => state = Healthy,
            Some("starting") => state = Waiting,
            Some("unhealthy") => {
                state = Failed;
                unhealthy = true;
            }
            _ => {}
        }
    }
    let mut m = Map::new();
    m.insert("service".into(), b.service.clone().into());
    m.insert("state".into(), state.as_str().into());
    let counts = |m: &mut Map<String, Value>| {
        m.insert("total".into(), b.total.into());
        m.insert("done".into(), b.done.into());
        m.insert("cached".into(), b.cached.into());
    };
    if let (Some(step), Some(of)) = (b.step, b.of) {
        m.insert("step".into(), step.into());
        m.insert("of".into(), of.into());
        counts(&mut m);
        if let Some(c) = &b.current {
            m.insert("current".into(), c.clone().into());
        }
        if let Some(d) = &b.detail {
            m.insert("detail".into(), d.clone().into());
        }
    } else {
        // A pull's row, and a row with no step yet: the detail comes before the layer's text.
        counts(&mut m);
        if let Some(d) = &b.detail {
            m.insert("detail".into(), d.clone().into());
        }
        if let Some(c) = &b.current {
            m.insert("current".into(), c.clone().into());
        }
        if let (Some(d), Some(s)) = (b.downloaded, b.size) {
            m.insert("downloaded".into(), num(d));
            m.insert("size".into(), num(s));
        }
    }
    if unhealthy {
        m.insert("detail".into(), "unhealthy".into());
    }
    Value::Object(m)
}
