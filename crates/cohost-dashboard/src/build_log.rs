//! The capped plain-text log of a progress record (DASH-HOST-STACK-020).

/// The cap: 2 MiB of UTF-8, the marker line and each line's `\n` counted.
pub const LOG_CAP_BYTES: usize = 2_097_152;

/// The longest start of `s` that fits in `max` bytes, never splitting a character.
fn cut_to(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The plain lines a record's build terminal yields, in order, within `cap` bytes: the oldest dropped behind a first line
/// `[<n> earlier lines dropped]`, and a line that alone passes the cap cut to fit, its start kept. `count` is every line added.
pub struct PlainLog {
    cap: usize,
    lines: Vec<String>,
    head: usize,
    /// The bytes of the kept lines, one `\n` each.
    size: usize,
    dropped: u64,
    count: u64,
}

impl Default for PlainLog {
    fn default() -> Self {
        Self::new()
    }
}

impl PlainLog {
    pub fn new() -> Self {
        Self::with_cap(LOG_CAP_BYTES)
    }

    pub fn with_cap(cap: usize) -> Self {
        PlainLog {
            cap,
            lines: Vec::new(),
            head: 0,
            size: 0,
            dropped: 0,
            count: 0,
        }
    }

    fn marker(&self) -> String {
        format!("[{} earlier lines dropped]", self.dropped)
    }

    fn marker_bytes(&self) -> usize {
        if self.dropped > 0 {
            self.marker().len() + 1
        } else {
            0
        }
    }

    // @spec DASH-HOST-STACK-020
    pub fn add(&mut self, line: &str) {
        self.count += 1;
        self.lines.push(line.to_string());
        self.size += line.len() + 1;
        while self.size + self.marker_bytes() > self.cap && self.lines.len() - self.head > 1 {
            self.size -= self.lines[self.head].len() + 1;
            self.lines[self.head] = String::new();
            self.head += 1;
            self.dropped += 1;
        }
        if self.head > 1024 && self.head * 2 > self.lines.len() {
            self.lines.drain(..self.head);
            self.head = 0;
        }
        if self.size + self.marker_bytes() > self.cap {
            // The one line left is too long on its own.
            let room = self.cap.saturating_sub(self.marker_bytes() + 1);
            let cut = cut_to(line, room).to_string();
            self.size = cut.len() + 1;
            *self.lines.last_mut().expect("a line was added") = cut;
        }
    }

    /// Every line added, the dropped ones included.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// The last `n` kept lines, the marker not counted as one.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let from = self.head.max(self.lines.len().saturating_sub(n));
        self.lines[from..].to_vec()
    }

    /// The log as a file: its lines, the marker first when any was dropped, each ended by `\n`.
    pub fn text(&self) -> String {
        let kept = &self.lines[self.head..];
        if self.dropped == 0 && kept.is_empty() {
            return String::new();
        }
        let mut out = String::with_capacity(self.size + self.marker_bytes());
        if self.dropped > 0 {
            out.push_str(&self.marker());
            out.push('\n');
        }
        for l in kept {
            out.push_str(l);
            out.push('\n');
        }
        out
    }
}
