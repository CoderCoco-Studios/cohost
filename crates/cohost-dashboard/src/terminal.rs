//! The build log's terminal (DSRV-TERM-001 to -011): the `vt100` crate's state machine, sized as the page's terminal, and a serialiser that
//! writes the scrollback and the screen as the bytes a fresh terminal of the same size turns back into them, for a page that joins late.
//! The serialiser reads each row's cells itself: the crate's formatted captures write an attribute as a change from the previous cell and
//! leave the pen set at a line break, where the blank row a line feed then scrolls in would take its background in xterm.js. A cell's
//! attributes are written as the shortest change from the cell before it. The terminal's own state machine is the `vt100` crate's, whose
//! few differences from xterm.js (DSRV-TERM-009 to -011) stand.
use std::num::NonZeroU16;
use vt100::Color;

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

    /// The scrollback rows oldest first and then the screen's rows, each with its cells' attributes, a wrapped row continuing into the next
    /// and any other ended by `\r\n`, then the attributes reset and the cursor moved to where it is (DSRV-TERM-005). Written into a new
    /// terminal of this size, the rows above the screen become its scrollback and the next frame's cursor-up redraws the live block in place.
    // @spec DSRV-TERM-001, DSRV-TERM-005
    pub fn serialise(&mut self) -> String {
        self.write_out(true)
    }

    /// The serialisation when its `stack-log` message fits `max` bytes, else the 20 screen rows alone, which a page restores in place of the
    /// scrollback it would have been sent: a terminal full of attribute changes serialises to more than a socket's queue holds, and a
    /// message that closes the socket is sent again on the next connection, for ever (DSRV-TERM-008).
    // @spec DSRV-TERM-008
    pub fn snapshot_within(&mut self, max: usize) -> String {
        let full = self.write_out(true);
        if json_len(&full) + MESSAGE_SLACK <= max {
            return full;
        }
        self.write_out(false)
    }

    /// `snapshot_within` the bound of a `/ws` message.
    pub fn snapshot(&mut self) -> String {
        self.snapshot_within(SNAPSHOT_MAX_BYTES)
    }

    /// The rows of the serialisation: the scrollback's when `scrollback`, and the screen's.
    fn write_out(&mut self, scrollback: bool) -> String {
        let screen = self.parser.screen_mut();
        let viewing = screen.scrollback();
        let held = if scrollback {
            screen.scrollback_len()
        } else {
            0
        };
        let mut out = String::new();
        let mut pen = Pen::default();
        for offset in (1..=held).rev() {
            screen.set_scrollback(offset);
            row(screen, 0, &mut out, &mut pen);
            line_break(screen, 0, &mut out, &mut pen);
        }
        screen.set_scrollback(0);
        for r in 0..ROWS {
            row(screen, r, &mut out, &mut pen);
            if r + 1 < ROWS {
                line_break(screen, r, &mut out, &mut pen);
            }
        }
        out.push_str(RESET);
        let (r, c) = screen.cursor_position();
        out.push_str(&format!("\x1b[{};{}H", r + 1, c + 1));
        screen.set_scrollback(viewing);
        out
    }
}

const RESET: &str = "\x1b[0m";

/// The most a snapshot's text may weigh as the JSON string of a `stack-log` message: half of a `/ws` socket's queue (DSRV-WS-004), so the
/// message and the others queued with it stay under the cap that closes the socket.
pub const SNAPSHOT_MAX_BYTES: usize = crate::feed::QUEUE_CAP / 2;

/// What the message's fields other than the snapshot's text weigh, with room to spare.
const MESSAGE_SLACK: usize = 256;

/// The bytes `s` takes as a JSON string's content: `"` and `\` and the short control escapes two, other control characters six
/// (`\u001b`), anything else as in UTF-8.
pub fn json_len(s: &str) -> usize {
    s.chars()
        .map(|c| match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            c if c < ' ' => 6,
            c => c.len_utf8(),
        })
        .sum()
}

/// What a cell's attributes come to for the escape that sets them.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Pen {
    fg: Color,
    bg: Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
}

impl Pen {
    fn of(cell: &vt100::Cell) -> Pen {
        Pen {
            fg: cell.fgcolor(),
            bg: cell.bgcolor(),
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            underline: cell.underline(),
            inverse: cell.inverse(),
        }
    }

    /// The escape that sets exactly these attributes from any others: the reset and what is set.
    fn escape(self) -> String {
        if self == Pen::default() {
            return RESET.to_string();
        }
        let mut params = vec!["0".to_string()];
        self.set(Pen::default(), &mut params);
        sgr(&params)
    }

    /// The parameters that move from `prev` to these attributes, each set or cleared singly. Bold and dim are cleared together by `22`,
    /// so clearing one sets the other again when it stays.
    fn set(self, prev: Pen, params: &mut Vec<String>) {
        let clears_weight = (prev.bold && !self.bold) || (prev.dim && !self.dim);
        if clears_weight {
            params.push("22".into());
        }
        if self.bold && (clears_weight || !prev.bold) {
            params.push("1".into());
        }
        if self.dim && (clears_weight || !prev.dim) {
            params.push("2".into());
        }
        for (now, before, on, off) in [
            (self.italic, prev.italic, "3", "23"),
            (self.underline, prev.underline, "4", "24"),
            (self.inverse, prev.inverse, "7", "27"),
        ] {
            if now != before {
                params.push((if now { on } else { off }).into());
            }
        }
        for (now, before, low, high, extended, off) in [
            (self.fg, prev.fg, 30, 90, 38, "39"),
            (self.bg, prev.bg, 40, 100, 48, "49"),
        ] {
            if now != before {
                if now == Color::Default {
                    params.push(off.into());
                } else {
                    colour(params, now, low, high, extended);
                }
            }
        }
    }

    /// The shortest escape that moves a cell written in the attributes `prev` to these: the changes alone, or the reset and everything
    /// set, whichever is shorter (the changes when they are as short).
    fn escape_from(self, prev: Pen) -> String {
        let reset = self.escape();
        let mut params = Vec::new();
        self.set(prev, &mut params);
        let changes = sgr(&params);
        if changes.len() <= reset.len() {
            changes
        } else {
            reset
        }
    }
}

fn sgr(params: &[String]) -> String {
    format!("\x1b[{}m", params.join(";"))
}

/// A colour's parameters: the basic eight from `low`, the bright eight from `high`, the rest of the palette and RGB after `extended`.
fn colour(params: &mut Vec<String>, c: Color, low: u8, high: u8, extended: u8) {
    match c {
        Color::Default => {}
        Color::Idx(n) if n < 8 => params.push((low + n).to_string()),
        Color::Idx(n) if n < 16 => params.push((high + n - 8).to_string()),
        Color::Idx(n) => params.push(format!("{extended};5;{n}")),
        Color::Rgb(r, g, b) => params.push(format!("{extended};2;{r};{g};{b}")),
    }
}

/// Row `r` of what the screen shows now: its cells up to the last one that is not blank in the default attributes, the attributes written
/// where they change and a space for a cell with no text.
fn row(screen: &vt100::Screen, r: u16, out: &mut String, pen: &mut Pen) {
    let last = (0..COLS)
        .rev()
        .find(|&c| {
            screen
                .cell(r, c)
                .is_some_and(|cell| cell.has_contents() || Pen::of(cell) != Pen::default())
        })
        .map_or(0, |c| usize::from(c) + 1);
    for c in 0..last {
        let Some(cell) = screen.cell(r, c as u16) else {
            continue;
        };
        if cell.is_wide_continuation() {
            continue;
        }
        let next = Pen::of(cell);
        if next != *pen {
            out.push_str(&next.escape_from(*pen));
            *pen = next;
        }
        if cell.has_contents() {
            out.push_str(cell.contents());
        } else {
            out.push(' ');
        }
    }
}

/// The end of row `r`: nothing after a row that wrapped, else the attributes reset and `\r\n`.
fn line_break(screen: &vt100::Screen, r: u16, out: &mut String, pen: &mut Pen) {
    if screen.row_wrapped(r) {
        return;
    }
    if *pen != Pen::default() {
        out.push_str(RESET);
        *pen = Pen::default();
    }
    out.push_str("\r\n");
}
