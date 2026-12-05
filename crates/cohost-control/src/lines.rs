//! Splitting one stream's chunks into lines (CTRL-STACK-038).

/// The longest output line kept, in UTF-16 code units as JavaScript counts a string; a longer one is dropped as it arrives and stands
/// as its length.
pub const LINE_MAX_CHARS: usize = 1_048_576;

/// One line of a stream: its text, or how long a dropped over-long line was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitLine {
    Line(String),
    Dropped(usize),
}

fn units(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Splits a stream's chunks into lines on `\n`, one trailing `\r` removed, holding a partial line until its end arrives or `end()` is
/// called. A line longer than `LINE_MAX_CHARS` is dropped as it arrives, no more of it held, and stands as its length.
// @spec CTRL-STACK-038
#[derive(Debug, Default)]
pub struct LineSplitter {
    rest: String,
    rest_units: usize,
    /// The length of the line being dropped, once the held line has passed the limit.
    dropping: Option<usize>,
}

impl LineSplitter {
    pub fn push(&mut self, chunk: &str) -> Vec<SplitLine> {
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(nl) = chunk[from..].find('\n') {
            out.push(self.close(&chunk[from..from + nl]));
            from += nl + 1;
        }
        self.hold(&chunk[from..]);
        out
    }

    pub fn end(&mut self) -> Vec<SplitLine> {
        if self.dropping.is_none() && self.rest.is_empty() {
            return Vec::new();
        }
        vec![self.close("")]
    }

    fn hold(&mut self, part: &str) {
        let n = units(part);
        if let Some(d) = &mut self.dropping {
            *d += n;
            return;
        }
        if self.rest_units + n > LINE_MAX_CHARS {
            self.dropping = Some(self.rest_units + n);
            self.rest.clear();
            self.rest_units = 0;
            return;
        }
        self.rest.push_str(part);
        self.rest_units += n;
    }

    fn close(&mut self, part: &str) -> SplitLine {
        self.hold(part);
        let dropped = self.dropping.take();
        let mut line = std::mem::take(&mut self.rest);
        self.rest_units = 0;
        if let Some(n) = dropped {
            return SplitLine::Dropped(n);
        }
        if line.ends_with('\r') {
            line.pop();
        }
        SplitLine::Line(line)
    }
}
