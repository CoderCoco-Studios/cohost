//! The build log's terminal (DSRV-TERM-001 to -007).
use std::num::NonZeroU16;

/// The terminal's width.
pub const COLS: u16 = 120;
/// The terminal's height.
pub const ROWS: u16 = 20;
/// The scrollback rows it keeps.
pub const SCROLLBACK: usize = 5000;

/// A headless terminal of 120 columns and 20 rows that keeps 5,000 scrollback rows, and its serialisation for a client that joins late.
pub struct BuildScreen {
    parser: vt100::Parser,
}

impl Default for BuildScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl BuildScreen {
    pub fn new() -> Self {
        Self::with_scrollback(SCROLLBACK)
    }

    /// A terminal that keeps `scrollback` rows: the bounds' tests use few.
    pub fn with_scrollback(scrollback: usize) -> Self {
        let rows = NonZeroU16::new(ROWS).expect("nonzero");
        let cols = NonZeroU16::new(COLS).expect("nonzero");
        BuildScreen {
            parser: vt100::Parser::new(rows, cols, scrollback),
        }
    }

    pub fn write(&mut self, data: &str) {
        self.parser.process(data.as_bytes());
    }

    pub fn write_bytes(&mut self, data: &[u8]) {
        self.parser.process(data);
    }

    /// The scrollback rows now held.
    pub fn scrollback_rows(&self) -> usize {
        self.parser.screen().scrollback_len()
    }

    pub fn serialise(&mut self) -> String {
        String::new()
    }
}
