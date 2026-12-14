//! The per-service rows a launch's or rebuild's `up` adds up to (CTRL-STACK-022 to 024, 040, 045 to 048, 054): collected from the build
//! events, the first failure, and the containers Compose acted on. Pure: it holds what the events said and nothing else; an event it does
//! not recognise changes no row.

use crate::build_events::{BuildEvent, SolveLog, SolveVertex};
use crate::build_terminal::plain_output_line;
use crate::util::{is_js_space, slice_utf16};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildRowState {
    Pulling,
    Pulled,
    Building,
    Cached,
    Built,
    Creating,
    Created,
    Starting,
    Started,
    Waiting,
    Healthy,
    Failed,
}

impl BuildRowState {
    pub fn as_str(self) -> &'static str {
        match self {
            BuildRowState::Pulling => "pulling",
            BuildRowState::Pulled => "pulled",
            BuildRowState::Building => "building",
            BuildRowState::Cached => "cached",
            BuildRowState::Built => "built",
            BuildRowState::Creating => "creating",
            BuildRowState::Created => "created",
            BuildRowState::Starting => "starting",
            BuildRowState::Started => "started",
            BuildRowState::Waiting => "waiting",
            BuildRowState::Healthy => "healthy",
            BuildRowState::Failed => "failed",
        }
    }
}

/// One Compose service's build.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildRow {
    pub service: String,
    pub state: BuildRowState,
    /// The numbered step started most recently, and the step count of its stage.
    pub step: Option<usize>,
    pub of: Option<usize>,
    /// Every stage's step count, summed.
    pub total: usize,
    /// Numbered steps done, and how many of them were cache hits.
    pub done: usize,
    pub cached: usize,
    /// The latest step's text, cut to 120 characters; for a pull, its latest layer's text.
    pub current: Option<String>,
    /// A pull's bytes downloaded and its size, summed over the layers whose size is known (CTRL-STACK-054).
    pub downloaded: Option<f64>,
    pub size: Option<f64>,
    /// Why a container failed: Compose's text, then `: ` and its details (CTRL-STACK-024).
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildFailure {
    /// The service whose step failed; `None` when the failing step belongs to no service.
    pub service: Option<String>,
    pub lines: Vec<String>,
}

/// The longest service name in `services` that `base` equals or ends with as `-<service>` (so `connector-discord` is not read as `discord`).
fn longest_suffix(base: &str, services: &[String]) -> Option<String> {
    services
        .iter()
        .filter(|s| base == s.as_str() || base.ends_with(&format!("-{s}")))
        .fold(None, |best: Option<&String>, s| match best {
            Some(b) if b.len() >= s.len() => Some(b),
            _ => Some(s),
        })
        .cloned()
}

/// The Compose service a container name belongs to: the service itself, or `<project>-<service>-<n>`.
pub fn container_service(name: &str, services: &[String]) -> Option<String> {
    if services.iter().any(|s| s == name) {
        return Some(name.to_string());
    }
    let (base, digits) = name.rsplit_once('-')?;
    if base.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    longest_suffix(base, services)
}

/// The service an image belongs to: a `docker.io/library/` prefix, a `@<digest>` and the tag removed, then equal to or ending in
/// `-<service>`; else the image name itself (CTRL-STACK-040, CTRL-STACK-069).
// @spec CTRL-STACK-069
pub fn image_service(image: &str, services: &[String]) -> String {
    let image = image.split_once('@').map_or(image, |(name, _)| name);
    let mut name = image.strip_prefix("docker.io/library/").unwrap_or(image);
    if let Some(colon) = name.rfind(':')
        && name.rfind('/').is_none_or(|slash| colon > slash)
    {
        name = &name[..colon];
    }
    longest_suffix(name, services).unwrap_or_else(|| name.to_string())
}

const ERROR_LINES: usize = 10;
/// The longest partial output line held for a step while waiting for its end.
const HELD_MAX: usize = 1_048_576;
const TEXT_MAX: usize = 120;

/// The row state each container event text names (CTRL-STACK-024); a status of `Error` fails the row whatever its text.
fn container_state(text: &str) -> Option<BuildRowState> {
    Some(match text {
        "Creating" | "Recreate" => BuildRowState::Creating,
        "Created" | "Recreated" => BuildRowState::Created,
        "Starting" => BuildRowState::Starting,
        "Started" | "Running" => BuildRowState::Started,
        "Waiting" => BuildRowState::Waiting,
        "Healthy" => BuildRowState::Healthy,
        _ => return None,
    })
}

/// Layer texts that mean the layer is fully present.
fn layer_done(text: &str) -> bool {
    matches!(
        text,
        "Download complete" | "Pull complete" | "Already exists"
    )
}

/// A step's service once attributed.
#[derive(Debug, Clone, PartialEq)]
enum Svc {
    Unset,
    /// Belongs to no service.
    NoService,
    Of(String),
}

struct Step {
    name: String,
    service: Svc,
}

/// The parts of a step name: the words inside its leading brackets and the text after them.
fn name_parts(name: &str) -> Option<(Vec<String>, String)> {
    let rest = name.strip_prefix('[')?;
    let close = rest.find(']')?;
    let words: Vec<String> = rest[..close]
        .split(is_js_space)
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    let text = rest[close + 1..].trim_start_matches(is_js_space);
    if text.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some((words, text.to_string()))
}

/// `[<word> internal] ...`: a step each target of a multi-target run loads its build definition with.
fn is_multi_mark(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('[') else {
        return false;
    };
    let Some(sp) = rest.find(is_js_space) else {
        return false;
    };
    sp > 0 && rest[sp..].starts_with(' ') && rest[sp + 1..].starts_with("internal]")
}

/// `<n>/<m>`.
fn numbered(word: &str) -> Option<(usize, usize)> {
    let (n, m) = word.split_once('/')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(n) && digits(m)).then(|| {
        (
            n.parse().unwrap_or(usize::MAX),
            m.parse().unwrap_or(usize::MAX),
        )
    })
}

struct NumberedStep {
    n: usize,
    m: usize,
    text: String,
    started: bool,
    done: bool,
    cached: bool,
}

#[derive(Default)]
struct Layer {
    current: f64,
    total: Option<f64>,
}

struct Row {
    service: String,
    state: BuildRowState,
    /// Each stage's step count, in the order the stages first appeared.
    stages: Vec<(String, usize)>,
    /// The numbered steps by step key, in the order they first appeared.
    steps: Vec<(String, NumberedStep)>,
    latest: Option<String>,
    /// A pulled image's layers: each one's latest bytes and size, and its latest text.
    layers: Option<HashMap<String, Layer>>,
    layer_text: Option<String>,
    detail: Option<String>,
}

impl Row {
    fn total(&self) -> usize {
        self.stages
            .iter()
            .fold(0usize, |a, (_, m)| a.saturating_add(*m))
    }
}

#[derive(Default)]
struct Output {
    lines: Vec<String>,
    rest: String,
}

/// Collects the build events of a launch's or rebuild's `up` into per-service rows, the first failure and the containers Compose acted on.
/// `services` are the Compose service names it may meet (the manifest's Compose names and the one-shots).
// @spec CTRL-STACK-022, CTRL-STACK-023, CTRL-STACK-024, CTRL-STACK-040, CTRL-STACK-045, CTRL-STACK-046, CTRL-STACK-047, CTRL-STACK-048, CTRL-STACK-054
pub struct BuildProgress {
    services: Vec<String>,
    rows: Vec<Row>,
    row_index: HashMap<String, usize>,
    steps: HashMap<String, Step>,
    /// Step records of steps not yet attributed, in arrival order, applied in that order once their service is known.
    waiting: Vec<(String, SolveVertex)>,
    multi: bool,
    image: Option<String>,
    /// Each digest's plain output: its last complete lines and the partial line waiting for its end.
    output: HashMap<String, Output>,
    fail: Option<(String, Vec<String>)>,
    containers: Vec<String>,
}

impl BuildProgress {
    pub fn new(services: Vec<String>) -> Self {
        Self {
            services,
            rows: Vec::new(),
            row_index: HashMap::new(),
            steps: HashMap::new(),
            waiting: Vec::new(),
            multi: false,
            image: None,
            output: HashMap::new(),
            fail: None,
            containers: Vec::new(),
        }
    }

    /// Takes one event; true when a row, the failure or the touched containers changed.
    pub fn push(&mut self, event: &BuildEvent) -> bool {
        match event {
            BuildEvent::Solve { vertexes, logs, .. } => {
                if logs.is_empty() && vertexes.is_empty() {
                    return false;
                }
                for l in logs {
                    self.on_log(l);
                }
                if vertexes.is_empty() {
                    return false;
                }
                let before = self.signature();
                for v in vertexes {
                    self.on_vertex(v);
                }
                self.signature() != before
            }
            BuildEvent::Compose {
                id,
                status,
                text,
                parent,
                current,
                total,
                ..
            } => {
                let before = self.signature();
                if let Some(parent) = parent {
                    self.on_layer(id, text, parent, *current, *total);
                    return self.signature() != before;
                }
                let (kind, name) = id.split_once(' ').unwrap_or((id.as_str(), ""));
                if kind == "Image" && !name.is_empty() {
                    if text == "Pulling" || text == "Pulled" || status == "Error" {
                        self.on_pull(name, text, status);
                    } else if text == "Building" && self.image.is_none() {
                        self.image = Some(image_service(name, &self.services));
                        self.attribute_pending();
                    } else if text == "Built" {
                        let service = image_service(name, &self.services);
                        if let Some(&i) = self.row_index.get(&service)
                            && self.rows[i].state != BuildRowState::Failed
                        {
                            self.rows[i].state = BuildRowState::Built;
                        }
                    }
                } else if kind == "Container" && !name.is_empty() {
                    if self.containers.is_empty() {
                        for r in &mut self.rows {
                            match r.state {
                                BuildRowState::Building => r.state = BuildRowState::Built,
                                BuildRowState::Pulling => r.state = BuildRowState::Pulled,
                                _ => {}
                            }
                        }
                    }
                    if !self.containers.iter().any(|c| c == name) {
                        self.containers.push(name.to_string());
                    }
                    self.on_container(name, status, text, event);
                }
                self.signature() != before
            }
            _ => false,
        }
    }

    pub fn rows(&self) -> Vec<BuildRow> {
        self.rows
            .iter()
            .map(|r| {
                if let Some(layers) = &r.layers {
                    let sized: Vec<&Layer> =
                        layers.values().filter(|l| l.total.is_some()).collect();
                    return BuildRow {
                        service: r.service.clone(),
                        state: r.state,
                        step: None,
                        of: None,
                        total: 0,
                        done: 0,
                        cached: 0,
                        current: r.layer_text.clone(),
                        downloaded: (!sized.is_empty())
                            .then(|| sized.iter().map(|l| l.current).sum()),
                        size: (!sized.is_empty())
                            .then(|| sized.iter().filter_map(|l| l.total).sum()),
                        detail: r.detail.clone(),
                    };
                }
                let latest = r
                    .latest
                    .as_ref()
                    .and_then(|k| r.steps.iter().find(|(key, _)| key == k))
                    .map(|(_, s)| s);
                let done: Vec<&NumberedStep> =
                    r.steps.iter().map(|(_, s)| s).filter(|s| s.done).collect();
                BuildRow {
                    service: r.service.clone(),
                    state: r.state,
                    step: latest.map(|s| s.n),
                    of: latest.map(|s| s.m),
                    total: r.total(),
                    done: done.len(),
                    cached: done.iter().filter(|s| s.cached).count(),
                    current: latest.map(|s| s.text.clone()),
                    downloaded: None,
                    size: None,
                    detail: r.detail.clone(),
                }
            })
            .collect()
    }

    /// The first failed step: its service (as attributed now) and its last output lines, then `ERROR: <error>`.
    pub fn failure(&self) -> Option<BuildFailure> {
        let (key, lines) = self.fail.as_ref()?;
        let service = match self.steps.get(key).map(|s| &s.service) {
            Some(Svc::Of(s)) => Some(s.clone()),
            _ => None,
        };
        Some(BuildFailure {
            service,
            lines: lines.clone(),
        })
    }

    /// The container names Compose has acted on, in first-seen order.
    pub fn touched(&self) -> Vec<String> {
        self.containers.clone()
    }

    /// The known services of the touched containers, in first-seen order.
    pub fn touched_services(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for n in &self.containers {
            if let Some(s) = container_service(n, &self.services)
                && !out.contains(&s)
            {
                out.push(s);
            }
        }
        out
    }

    fn signature(&self) -> (Vec<BuildRow>, Option<BuildFailure>, usize) {
        (self.rows(), self.failure(), self.containers.len())
    }

    fn row(&mut self, service: &str) -> usize {
        if let Some(&i) = self.row_index.get(service) {
            return i;
        }
        let i = self.rows.len();
        self.rows.push(Row {
            service: service.into(),
            state: BuildRowState::Building,
            stages: Vec::new(),
            steps: Vec::new(),
            latest: None,
            layers: None,
            layer_text: None,
            detail: None,
        });
        self.row_index.insert(service.into(), i);
        i
    }

    /// A container's lifecycle event: its service's row, added if it has none, takes the state the event names (CTRL-STACK-024).
    fn on_container(&mut self, name: &str, status: &str, text: &str, event: &BuildEvent) {
        let state = if status == "Error" {
            Some(BuildRowState::Failed)
        } else {
            container_state(text)
        };
        let Some(state) = state else { return };
        let service = container_service(name, &self.services).unwrap_or_else(|| name.to_string());
        let i = self.row(&service);
        if self.rows[i].state == BuildRowState::Failed {
            return;
        }
        self.rows[i].state = state;
        if state == BuildRowState::Failed {
            let details = match event {
                BuildEvent::Compose {
                    details: Some(d), ..
                } if !d.is_empty() => Some(d.clone()),
                _ => None,
            };
            self.rows[i].detail = Some(match details {
                Some(d) => format!("{text}: {d}"),
                None => text.to_string(),
            });
        }
    }

    /// An `Image <ref>` pull event: `Pulling` adds the image's row, `Pulled` ends it, an `Error` status fails it (CTRL-STACK-054).
    fn on_pull(&mut self, reference: &str, text: &str, status: &str) {
        let service = image_service(reference, &self.services);
        let existing = self.row_index.get(&service).copied();
        if text == "Pulling" && status != "Error" {
            if existing.is_some() {
                return;
            }
            let i = self.row(&service);
            self.rows[i].state = BuildRowState::Pulling;
            self.rows[i].layers = Some(HashMap::new());
            return;
        }
        let Some(i) = existing else { return };
        if self.rows[i].layers.is_none() || self.rows[i].state == BuildRowState::Failed {
            return;
        }
        self.rows[i].state = if status == "Error" {
            BuildRowState::Failed
        } else {
            BuildRowState::Pulled
        };
    }

    /// One layer of a pull: its bytes while downloading, complete once present; the row's text follows it (CTRL-STACK-054).
    fn on_layer(
        &mut self,
        id: &str,
        text: &str,
        parent: &str,
        current: Option<f64>,
        total: Option<f64>,
    ) {
        let Some((kind, rest)) = parent.split_once(' ') else {
            return;
        };
        if kind != "Image" || rest.is_empty() {
            return;
        }
        let Some(&i) = self.row_index.get(&image_service(rest, &self.services)) else {
            return;
        };
        let Some(layers) = self.rows[i].layers.as_mut() else {
            return;
        };
        let l = layers.entry(id.to_string()).or_default();
        if text == "Downloading" {
            if let Some(c) = current {
                l.current = c;
            }
            if let Some(t) = total {
                l.total = Some(t);
            }
        } else if layer_done(text)
            && let Some(t) = l.total
        {
            l.current = t;
        }
        if !text.is_empty() {
            self.rows[i].layer_text = Some(slice_utf16(text, TEXT_MAX));
        }
    }

    fn on_log(&mut self, l: &SolveLog) {
        let o = self.output.entry(l.vertex.clone()).or_default();
        let joined = format!("{}{}", o.rest, l.text);
        let mut parts: Vec<&str> = joined.split('\n').collect();
        let rest = parts.pop().unwrap_or("");
        // Only the text after the last \r is ever shown.
        let shown = rest.rfind('\r').map_or(rest, |i| &rest[i + 1..]);
        let held = slice_utf16(shown, HELD_MAX);
        let new_lines: Vec<String> = parts.iter().map(|p| plain_output_line(p)).collect();
        o.rest = held;
        o.lines.extend(new_lines);
        if o.lines.len() > ERROR_LINES {
            let extra = o.lines.len() - ERROR_LINES;
            o.lines.drain(..extra);
        }
    }

    fn on_vertex(&mut self, v: &SolveVertex) {
        if is_multi_mark(&v.name) && !self.multi {
            self.multi = true;
            self.attribute_pending();
        }
        let key = format!("{}\n{}", v.digest, v.name);
        self.steps.entry(key.clone()).or_insert_with(|| Step {
            name: v.name.clone(),
            service: Svc::Unset,
        });
        if let Some(error) = &v.error
            && self.fail.is_none()
        {
            let (mut lines, rest) = match self.output.get(&v.digest) {
                Some(o) => (o.lines.clone(), o.rest.clone()),
                None => (Vec::new(), String::new()),
            };
            if !rest.is_empty() {
                lines.push(plain_output_line(&rest));
            }
            let skip = lines.len().saturating_sub(ERROR_LINES);
            let mut kept: Vec<String> = lines.split_off(skip);
            kept.push(format!("ERROR: {error}"));
            self.fail = Some((key.clone(), kept));
        }
        if self.settle(&key) {
            if let Svc::Of(service) = self.steps[&key].service.clone() {
                let r = self.row(&service);
                self.apply(r, &key, v);
            }
        } else {
            self.waiting.push((key, v.clone()));
        }
    }

    /// Attributes every step still waiting for a service, now that the run's kind or its image is known.
    fn attribute_pending(&mut self) {
        let waiting = std::mem::take(&mut self.waiting);
        for (key, v) in waiting {
            if !self.settle(&key) {
                self.waiting.push((key, v));
            } else if let Svc::Of(service) = self.steps[&key].service.clone() {
                let r = self.row(&service);
                self.apply(r, &key, &v);
            }
        }
    }

    /// Settles a step's service if it can be known now; false while it cannot (a single-target run with no image named yet).
    fn settle(&mut self, key: &str) -> bool {
        if self.steps[key].service != Svc::Unset {
            return true;
        }
        if self.multi {
            let words = name_parts(&self.steps[key].name)
                .map(|(w, _)| w)
                .unwrap_or_default();
            let service = if words.is_empty() || (words.len() == 1 && words[0] == "internal") {
                Svc::NoService
            } else {
                Svc::Of(words[0].clone())
            };
            self.steps.get_mut(key).expect("the step exists").service = service;
            return true;
        }
        let Some(image) = self.image.clone() else {
            return false;
        };
        self.steps.get_mut(key).expect("the step exists").service = Svc::Of(image);
        true
    }

    fn apply(&mut self, r: usize, key: &str, v: &SolveVertex) {
        if v.error.is_some() {
            self.rows[r].state = BuildRowState::Failed;
        }
        let name = self.steps[key].name.clone();
        let Some((words, text)) = name_parts(&name) else {
            return;
        };
        let Some((n, m)) = words.last().and_then(|w| numbered(w)) else {
            return;
        };
        let stage_words: &[String] = if self.multi {
            words.get(1..words.len() - 1).unwrap_or(&[])
        } else {
            &words[..words.len() - 1]
        };
        let row = &mut self.rows[r];
        let pos = row.steps.iter().position(|(k, _)| k == key);
        let idx = match pos {
            Some(i) => i,
            None => {
                let stage = stage_words.join(" ");
                match row.stages.iter_mut().find(|(s, _)| *s == stage) {
                    Some(entry) => entry.1 = m,
                    None => row.stages.push((stage.clone(), m)),
                }
                row.steps.push((
                    key.to_string(),
                    NumberedStep {
                        n,
                        m,
                        text: slice_utf16(&text, TEXT_MAX),
                        started: false,
                        done: false,
                        cached: false,
                    },
                ));
                row.steps.len() - 1
            }
        };
        if v.cached {
            row.steps[idx].1.cached = true;
        }
        if v.started.is_some() && !row.steps[idx].1.started {
            row.steps[idx].1.started = true;
            row.latest = Some(key.to_string());
            if matches!(row.state, BuildRowState::Cached | BuildRowState::Built) {
                row.state = BuildRowState::Building;
            }
        }
        if v.completed.is_some() && v.error.is_none() {
            row.steps[idx].1.done = true;
        }
        if !matches!(
            row.state,
            BuildRowState::Building | BuildRowState::Cached | BuildRowState::Built
        ) {
            return; // failed, or its container has taken over
        }
        let done: Vec<&NumberedStep> = row
            .steps
            .iter()
            .map(|(_, s)| s)
            .filter(|s| s.done)
            .collect();
        if !done.is_empty() && done.len() == row.total() {
            row.state = if done.iter().all(|s| s.cached) {
                BuildRowState::Cached
            } else {
                BuildRowState::Built
            };
        }
    }
}
