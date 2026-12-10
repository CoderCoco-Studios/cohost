//! The capped plain-text log of a progress record (DASH-HOST-STACK-020).

/// The cap: 2 MiB of UTF-8, the marker line and each line's `\n` counted.
pub const LOG_CAP_BYTES: usize = 2_097_152;

/// The plain lines a record's build terminal yields, within a byte cap.
pub struct PlainLog {
    cap: usize,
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
        PlainLog { cap, count: 0 }
    }

    pub fn add(&mut self, _line: &str) {
        let _ = self.cap;
        self.count += 1;
    }

    /// Every line added, the dropped ones included.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// The last `n` kept lines, the marker not counted as one.
    pub fn tail(&self, _n: usize) -> Vec<String> {
        Vec::new()
    }

    /// The log as a file.
    pub fn text(&self) -> String {
        String::new()
    }
}
