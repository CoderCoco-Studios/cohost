//! The console view of a launch's or rebuild's build: the same build events `BuildProgress` reads, rendered as a byte stream of text and
//! ANSI control sequences for a terminal exactly 120 columns wide, the way a console build shows it. A scroll area that only grows (step
//! output, completion lines, warnings, Compose's events, text lines) and, below it, a live block of the steps running now, redrawn in
//! place frame by frame. Beside the bytes it yields every scroll-area line as plain text.

use crate::build_events::{BuildEvent, SolveStatusEntry, SolveVertex};
use crate::timestamp::parse_rfc3339_ms;
use crate::util::slice_utf16;
use std::collections::HashMap;

/// The width the renderer draws for; a live-block line is cut to one less, so no line wraps.
pub const TERMINAL_COLUMNS: usize = 120;
/// The visible characters a scroll-area line keeps.
pub const LINE_VISIBLE_MAX: usize = 4096;
const LIVE_COLUMNS: usize = TERMINAL_COLUMNS - 1;
const LIVE_LINES: usize = 12;
const BAR_WIDTH: usize = 20;
/// The longest partial output line a step holds while waiting for its end.
const HELD_MAX: usize = 1_048_576;

const ESC: char = '\u{1b}';
const RESET: &str = "\u{1b}[0m";
/// The renderer's own colours: the basic sixteen, bold and reset only, never dim (CTRL-STACK-044).
mod colour {
    pub const RED: &str = "31";
    pub const GREEN: &str = "32";
    pub const YELLOW: &str = "33";
    pub const BLUE: &str = "34";
    pub const GREY: &str = "90";
    pub const BOLD_GREEN: &str = "1;32";
    pub const BOLD_RED: &str = "1;31";
}

fn in_range(c: u32, lo: u32, hi: u32) -> bool {
    (lo..=hi).contains(&c)
}

/// A control character other than tab: C0, DEL and C1.
fn is_control(c: u32) -> bool {
    (c < 0x20 && c != 0x09) || c == 0x7f || in_range(c, 0x80, 0x9f)
}

/// Where the escape sequence starting at `i` (an ESC) ends, and whether it is an SGR (`ESC [ <digits ; :> m`).
fn escape_at(s: &[char], i: usize) -> (usize, bool) {
    let n = s.len();
    if i + 1 >= n {
        return (n, false);
    }
    let k = s[i + 1];
    if k == '[' {
        let mut j = i + 2;
        while j < n && in_range(s[j] as u32, 0x30, 0x3f) {
            j += 1;
        }
        let params_end = j;
        let params_ok = s[i + 2..j]
            .iter()
            .all(|c| c.is_ascii_digit() || *c == ';' || *c == ':');
        while j < n && in_range(s[j] as u32, 0x20, 0x2f) {
            j += 1;
        }
        if j < n && in_range(s[j] as u32, 0x40, 0x7e) {
            return (j + 1, s[j] == 'm' && j == params_end && params_ok);
        }
        return (j, false);
    }
    if "]PX^_".contains(k) {
        // OSC, DCS, SOS, PM, APC: a string ended by BEL or ST (`ESC \`); an unterminated one runs to the end of the line.
        let mut j = i + 2;
        while j < n {
            if s[j] == '\u{7}' {
                return (j + 1, false);
            }
            if s[j] == ESC && s.get(j + 1) == Some(&'\\') {
                return (j + 2, false);
            }
            j += 1;
        }
        return (n, false);
    }
    let mut j = i + 1;
    while j < n && in_range(s[j] as u32, 0x20, 0x2f) {
        j += 1;
    }
    if j < n && in_range(s[j] as u32, 0x30, 0x7e) {
        j += 1;
    }
    (j, false)
}

/// `s` with every escape sequence but SGR (all of them when `keep_sgr` is false) and every control character but tab removed, cut after
/// `max` visible characters (UTF-16 units): an SGR is never split, none after the cut is kept, and a surrogate pair is never split.
fn clean(s: &str, keep_sgr: bool, max: usize) -> String {
    let v: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut visible = 0usize;
    let mut i = 0;
    while i < v.len() && visible < max {
        let c = v[i];
        if c == ESC {
            let (end, sgr) = escape_at(&v, i);
            if keep_sgr && sgr {
                out.extend(&v[i..end]);
            }
            i = end;
            continue;
        }
        if is_control(c as u32) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < v.len() && v[j] != ESC && !is_control(v[j] as u32) {
            let w = v[j].len_utf16();
            if visible + w > max {
                break;
            }
            visible += w;
            out.push(v[j]);
            j += 1;
        }
        if j == i {
            break; // the next character does not fit
        }
        i = j;
    }
    out
}

/// Code points a terminal draws in no column: combining marks, zero-width spaces and joiners, variation selectors.
const ZERO_WIDTH: &[(u32, u32)] = &[
    (0x0300, 0x036f),
    (0x0483, 0x0489),
    (0x0591, 0x05bd),
    (0x0610, 0x061a),
    (0x064b, 0x065f),
    (0x1ab0, 0x1aff),
    (0x1dc0, 0x1dff),
    (0x200b, 0x200f),
    (0x20d0, 0x20ff),
    (0xfe00, 0xfe0f),
    (0xfe20, 0xfe2f),
    (0xe0100, 0xe01ef),
];
/// Code points a terminal draws in two columns: East Asian Wide and Fullwidth, and emoji.
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115f),
    (0x231a, 0x231b),
    (0x2329, 0x232a),
    (0x23e9, 0x23ec),
    (0x23f0, 0x23f0),
    (0x23f3, 0x23f3),
    (0x25fd, 0x25fe),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267f, 0x267f),
    (0x2693, 0x2693),
    (0x26a1, 0x26a1),
    (0x26aa, 0x26ab),
    (0x26bd, 0x26be),
    (0x26c4, 0x26c5),
    (0x26ce, 0x26ce),
    (0x26d4, 0x26d4),
    (0x26ea, 0x26ea),
    (0x26f2, 0x26f3),
    (0x26f5, 0x26f5),
    (0x26fa, 0x26fa),
    (0x26fd, 0x26fd),
    (0x2705, 0x2705),
    (0x270a, 0x270b),
    (0x2728, 0x2728),
    (0x274c, 0x274c),
    (0x274e, 0x274e),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27b0, 0x27b0),
    (0x27bf, 0x27bf),
    (0x2b1b, 0x2b1c),
    (0x2b50, 0x2b50),
    (0x2b55, 0x2b55),
    (0x2e80, 0x303e),
    (0x3041, 0x33ff),
    (0x3400, 0x4dbf),
    (0x4e00, 0x9fff),
    (0xa000, 0xa4cf),
    (0xa960, 0xa97f),
    (0xac00, 0xd7a3),
    (0xf900, 0xfaff),
    (0xfe10, 0xfe19),
    (0xfe30, 0xfe6f),
    (0xff00, 0xff60),
    (0xffe0, 0xffe6),
    (0x16fe0, 0x18cff),
    (0x1b000, 0x1b2ff),
    (0x1f004, 0x1f004),
    (0x1f0cf, 0x1f0cf),
    (0x1f18e, 0x1f18e),
    (0x1f191, 0x1f19a),
    (0x1f200, 0x1f2ff),
    (0x1f300, 0x1f64f),
    (0x1f680, 0x1f6ff),
    (0x1f7e0, 0x1f7eb),
    (0x1f90c, 0x1f9ff),
    (0x1fa70, 0x1faff),
    (0x20000, 0x2fffd),
    (0x30000, 0x3fffd),
];

fn in_table(c: u32, table: &[(u32, u32)]) -> bool {
    table.iter().any(|(lo, hi)| in_range(c, *lo, *hi))
}

/// The columns a terminal draws one code point in: 0, 1 or 2.
fn columns_of(c: u32) -> usize {
    if in_table(c, ZERO_WIDTH) {
        0
    } else if in_table(c, WIDE) {
        2
    } else {
        1
    }
}

/// A live-block line that fits `max` columns: tabs shown as one space, then cut by display width, a wide character two columns and a
/// combining mark none, walking whole code points so a surrogate pair is never split (CTRL-STACK-042).
fn fit_columns(line: &str, max: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for ch in line.replace('\t', " ").chars() {
        let w = columns_of(ch as u32);
        if used + w > max {
            break;
        }
        used += w;
        out.push(ch);
    }
    out
}

fn after_last_cr(line: &str) -> &str {
    line.rfind('\r').map_or(line, |i| &line[i + 1..])
}

/// A scroll-area line's text: the text after its last `\r`, SGR kept, other escapes and controls removed, cut, then reset.
fn scroll_text(line: &str) -> String {
    clean(after_last_cr(line), true, LINE_VISIBLE_MAX) + RESET
}

/// A line of a step's output as plain text, processed as the terminal processes it and every escape sequence removed.
pub fn plain_output_line(line: &str) -> String {
    clean(after_last_cr(line), false, LINE_VISIBLE_MAX)
}

/// Every escape sequence and control character but tab removed.
pub fn strip_escapes(s: &str) -> String {
    clean(s, false, usize::MAX)
}

/// `<s>.<d>s` below a minute, `<m>m<ss>s` from a minute up.
// @spec CTRL-STACK-050
pub fn format_duration(ms: f64) -> String {
    let tenths = (ms.max(0.0) / 100.0).round() as i64;
    if tenths < 600 {
        return format!("{}.{}s", tenths / 10, tenths % 10);
    }
    let secs = tenths / 10;
    format!("{}m{:02}s", secs / 60, secs % 60)
}

/// JavaScript's `Number.prototype.toFixed(1)` of a non-negative number: the exact decimal value rounded to one place, a tie going up.
fn to_fixed_1(x: f64) -> String {
    let exact = format!("{x:.60}");
    let (int_part, frac) = exact.split_once('.').unwrap_or((&exact, "0"));
    let digits: Vec<u8> = frac.bytes().map(|b| b - b'0').collect();
    let mut n: u128 = int_part.parse::<u128>().unwrap_or(0) * 10 + u128::from(digits[0]);
    if digits.get(1).is_some_and(|d| *d >= 5) {
        n += 1;
    }
    format!("{}.{}", n / 10, n % 10)
}

/// A byte count in kB, MB or GB.
fn size(bytes: f64) -> String {
    if bytes < 1e6 {
        format!("{}kB", to_fixed_1(bytes / 1e3))
    } else if bytes < 1e9 {
        format!("{}MB", to_fixed_1(bytes / 1e6))
    } else {
        format!("{}GB", to_fixed_1(bytes / 1e9))
    }
}

fn bar(current: f64, total: f64) -> String {
    let filled = if total > 0.0 {
        ((current / total).clamp(0.0, 1.0) * BAR_WIDTH as f64).round() as usize
    } else {
        0
    };
    if filled >= BAR_WIDTH {
        "=".repeat(BAR_WIDTH)
    } else if filled == 0 {
        " ".repeat(BAR_WIDTH)
    } else {
        format!(
            "{}>{}",
            "=".repeat(filled - 1),
            " ".repeat(BAR_WIDTH - filled)
        )
    }
}

fn time(t: &Option<String>) -> Option<f64> {
    t.as_deref().and_then(parse_rfc3339_ms)
}

/// One step (a digest and a name) as the terminal knows it.
struct Step {
    n: usize,
    digest: String,
    name: String,
    started_at: Option<f64>,
    completed: bool,
    cached: bool,
    /// The partial output line waiting for its end.
    rest: String,
}

/// Takes a line of plain text.
pub type OnPlain = Box<dyn Fn(&str) + Send>;

pub struct BuildTerminalOptions {
    /// When the stream started (epoch ms): the `FINISHED`/`FAILED` duration counts from it.
    pub start: f64,
    /// Takes each scroll-area line as plain text, in the order appended (CTRL-STACK-052).
    pub on_plain: Option<OnPlain>,
}

/// Renders build events as a console build: `push` takes each event, `line` adds a line of the caller's, `frame(now)` returns the bytes to
/// write since the previous frame, and `finish(ok, now)` ends the stream. Pure: no clock and no I/O of its own.
// @spec CTRL-STACK-041, CTRL-STACK-042, CTRL-STACK-043, CTRL-STACK-044, CTRL-STACK-049, CTRL-STACK-051, CTRL-STACK-052
pub struct BuildTerminal {
    o: BuildTerminalOptions,
    steps: Vec<Step>,
    by_key: HashMap<String, usize>,
    /// For each digest, the step whose record with that digest arrived most recently: the one its output is shown under.
    by_digest: HashMap<String, usize>,
    /// Each digest's statuses, the latest record per id, in the order the ids first appeared.
    statuses: HashMap<String, Vec<SolveStatusEntry>>,
    compose_text: HashMap<String, String>,
    pending: Vec<String>,
    /// The step of the previous scroll-area line when that line was step output.
    output_of: Option<usize>,
    block_lines: usize,
    block_text: String,
    finished: bool,
}

impl BuildTerminal {
    pub fn new(o: BuildTerminalOptions) -> Self {
        Self {
            o,
            steps: Vec::new(),
            by_key: HashMap::new(),
            by_digest: HashMap::new(),
            statuses: HashMap::new(),
            compose_text: HashMap::new(),
            pending: Vec::new(),
            output_of: None,
            block_lines: 0,
            block_text: String::new(),
            finished: false,
        }
    }

    pub fn push(&mut self, event: &BuildEvent) {
        if self.finished {
            return;
        }
        match event {
            BuildEvent::Solve {
                vertexes,
                statuses,
                logs,
                warnings,
            } => {
                let mut completions: Vec<(usize, &SolveVertex)> = Vec::new();
                for v in vertexes {
                    let i = self.step(&v.digest, &v.name);
                    let step = &mut self.steps[i];
                    if step.started_at.is_none() && v.started.is_some() {
                        step.started_at = time(&v.started);
                    }
                    if v.cached {
                        step.cached = true;
                    }
                    if v.completed.is_some() && !step.completed {
                        step.completed = true;
                        completions.push((i, v));
                    }
                }
                for s in statuses {
                    let list = self.statuses.entry(s.vertex.clone()).or_default();
                    match list.iter_mut().find(|e| e.id == s.id) {
                        Some(e) => *e = s.clone(),
                        None => list.push(s.clone()),
                    }
                }
                for l in logs {
                    let i = match self.by_digest.get(&l.vertex) {
                        Some(i) => *i,
                        None => self.step(&l.vertex, ""),
                    };
                    self.output(i, &l.text);
                }
                for (i, v) in completions {
                    self.complete(i, v);
                }
                for w in warnings {
                    let line = self.coloured(colour::YELLOW, &format!("WARNING: {}", w.text));
                    self.append(line);
                }
            }
            BuildEvent::Compose {
                id, status, text, ..
            } => {
                if self.compose_text.get(id) == Some(text) {
                    return;
                }
                self.compose_text.insert(id.clone(), text.clone());
                let line = format!("{id} {text}");
                let rendered = if status == "Done" {
                    self.coloured(colour::GREEN, &line)
                } else {
                    scroll_text(&line)
                };
                self.append(rendered);
            }
            BuildEvent::ComposeError { message } => {
                let mut lines: Vec<&str> = message.split('\n').collect();
                if lines.len() > 1 && lines.last() == Some(&"") {
                    lines.pop();
                }
                for l in lines {
                    let rendered = self.coloured(colour::RED, l);
                    self.append(rendered);
                }
            }
            BuildEvent::Text { line, .. } => {
                let rendered = scroll_text(line);
                self.append(rendered);
            }
        }
    }

    /// Appends a line of the caller's (restart-all's lines, the dashboard's own) as a text event's line is.
    pub fn line(&mut self, text: &str) {
        if !self.finished {
            let rendered = scroll_text(text);
            self.append(rendered);
        }
    }

    /// The bytes since the previous frame: up over the previous live block to column 1, erase down, the new scroll-area lines, then the
    /// current live block; empty when no line was appended and the block reads the same.
    pub fn frame(&mut self, now: f64) -> String {
        let block = self.block(now);
        let text = block.join("\n");
        if self.pending.is_empty() && text == self.block_text {
            return String::new();
        }
        let mut out = if self.block_lines > 0 {
            format!("{ESC}[{}A\r", self.block_lines)
        } else {
            String::new()
        };
        out.push_str(&format!("{ESC}[J"));
        for l in &self.pending {
            out.push_str(l);
            out.push_str("\r\n");
        }
        for l in &block {
            out.push_str(l);
            out.push_str("\r\n");
        }
        self.pending.clear();
        self.block_lines = block.len();
        self.block_text = text;
        out
    }

    /// Ends the stream: held output written, the live block erased and `FINISHED` or `FAILED` appended.
    pub fn finish(&mut self, ok: bool, now: f64) {
        if self.finished {
            return;
        }
        for i in 0..self.steps.len() {
            self.flush(i);
        }
        let text = format!(
            "{} {}",
            if ok { "FINISHED" } else { "FAILED" },
            format_duration(now - self.o.start)
        );
        let rendered = self.coloured(
            if ok {
                colour::BOLD_GREEN
            } else {
                colour::BOLD_RED
            },
            &text,
        );
        self.append(rendered);
        self.finished = true;
    }

    fn step(&mut self, digest: &str, name: &str) -> usize {
        let key = format!("{digest}\n{name}");
        let i = match self.by_key.get(&key) {
            Some(i) => *i,
            None => {
                let i = self.steps.len();
                self.steps.push(Step {
                    n: i + 1,
                    digest: digest.into(),
                    name: name.into(),
                    started_at: None,
                    completed: false,
                    cached: false,
                    rest: String::new(),
                });
                self.by_key.insert(key, i);
                i
            }
        };
        self.by_digest.insert(digest.to_string(), i);
        i
    }

    fn coloured(&self, colour: &str, text: &str) -> String {
        format!("{ESC}[{colour}m{}", scroll_text(text))
    }

    fn append(&mut self, rendered: String) {
        if let Some(f) = &self.o.on_plain {
            // A consumer's failure must not stop the rendering.
            let plain = strip_escapes(&rendered);
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&plain)));
        }
        self.pending.push(rendered);
        self.output_of = None;
    }

    fn output(&mut self, i: usize, text: &str) {
        let joined = format!("{}{}", self.steps[i].rest, text);
        let mut parts: Vec<&str> = joined.split('\n').collect();
        let rest_full = parts.pop().unwrap_or("");
        let rest = after_last_cr(rest_full); // only the text after the last \r is ever shown
        let held = if rest.encode_utf16().count() > HELD_MAX {
            slice_utf16(rest, HELD_MAX)
        } else {
            rest.to_string()
        };
        let lines: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
        self.steps[i].rest = held;
        for p in lines {
            self.output_line(i, &p);
        }
    }

    fn flush(&mut self, i: usize) {
        if self.steps[i].rest.is_empty() {
            return;
        }
        let rest = std::mem::take(&mut self.steps[i].rest);
        self.output_line(i, &rest);
    }

    fn output_line(&mut self, i: usize, raw: &str) {
        let (n, name) = (self.steps[i].n, self.steps[i].name.clone());
        if self.output_of != Some(i) {
            let header = self.coloured(colour::GREY, &format!("#{n} {name}"));
            self.append(header);
        }
        self.append(format!(
            "{ESC}[{}m#{n} {RESET}{}",
            colour::GREY,
            scroll_text(raw)
        ));
        self.output_of = Some(i);
    }

    fn complete(&mut self, i: usize, v: &SolveVertex) {
        self.flush(i);
        let (name, cached, step_started) = (
            self.steps[i].name.clone(),
            self.steps[i].cached,
            self.steps[i].started_at,
        );
        let started = time(&v.started).or(step_started);
        let completed = time(&v.completed);
        let duration = format_duration(match (started, completed) {
            (Some(s), Some(c)) => c - s,
            _ => 0.0,
        });
        if let Some(error) = &v.error {
            let head = self.coloured(colour::RED, &format!("=> ERROR {name} {duration}"));
            self.append(head);
            for l in error.split('\n') {
                let rendered = self.coloured(colour::RED, l);
                self.append(rendered);
            }
        } else if cached {
            let rendered = self.coloured(colour::BLUE, &format!("=> CACHED {name}"));
            self.append(rendered);
        } else {
            let rendered = self.coloured(colour::BLUE, &format!("=> {name} {duration}"));
            self.append(rendered);
        }
    }

    /// The live block: running steps oldest first, each with its bars, at most 12 lines, each cut to 119 display columns.
    fn block(&self, now: f64) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        let mut running: Vec<&Step> = self
            .steps
            .iter()
            .filter(|s| s.started_at.is_some() && !s.completed)
            .collect();
        running.sort_by(|a, b| {
            a.started_at
                .partial_cmp(&b.started_at)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.n.cmp(&b.n))
        });
        let cut = |l: String| fit_columns(&l, LIVE_COLUMNS);
        let groups: Vec<Vec<String>> = running
            .iter()
            .map(|s| {
                let mut g = vec![cut(format!(
                    "=> {} {}",
                    strip_escapes(&s.name),
                    format_duration(now - s.started_at.unwrap_or(now))
                ))];
                for st in self
                    .statuses
                    .get(&s.digest)
                    .into_iter()
                    .flatten()
                    .filter(|st| st.completed.is_none() && st.total.is_some())
                {
                    let total = st.total.unwrap_or(0.0);
                    g.push(cut(format!(
                        "   {} [{}] {}/{}",
                        strip_escapes(&st.id),
                        bar(st.current, total),
                        size(st.current),
                        size(total)
                    )));
                }
                g
            })
            .collect();
        let all: Vec<String> = groups.iter().flatten().cloned().collect();
        if all.len() <= LIVE_LINES {
            return all;
        }
        let mut out: Vec<String> = Vec::new();
        let mut shown = 0;
        for g in &groups {
            if out.len() >= LIVE_LINES - 1 {
                break;
            }
            shown += 1;
            for l in g {
                if out.len() >= LIVE_LINES - 1 {
                    break;
                }
                out.push(l.clone());
            }
        }
        out.push(cut(format!("... {} more running", running.len() - shown)));
        out
    }
}
