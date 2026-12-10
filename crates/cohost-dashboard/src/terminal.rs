//! The build log's terminal (DSRV-TERM-001 to -007): the `vt100` crate's state machine, sized as the page's terminal, and a serialiser that
//! writes the scrollback and the screen as the bytes a fresh terminal of the same size turns back into them, for a page that joins late.
//! The serialiser reads each row's cells itself: the crate's formatted captures write an attribute as a change from the previous cell and
//! leave the pen set at a line break, where the blank row a line feed then scrolls in would take its background in xterm.js.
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
        let screen = self.parser.screen_mut();
        let viewing = screen.scrollback();
        let held = screen.scrollback_len();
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

    /// The escape that sets exactly these attributes from any others.
    fn escape(self) -> String {
        if self == Pen::default() {
            return RESET.to_string();
        }
        let mut s = String::from("\x1b[0");
        for (on, code) in [
            (self.bold, "1"),
            (self.dim, "2"),
            (self.italic, "3"),
            (self.underline, "4"),
            (self.inverse, "7"),
        ] {
            if on {
                s.push(';');
                s.push_str(code);
            }
        }
        colour(&mut s, self.fg, 30, 90, 38);
        colour(&mut s, self.bg, 40, 100, 48);
        s.push('m');
        s
    }
}

/// A colour's parameters: the basic eight from `low`, the bright eight from `high`, the rest of the palette and RGB after `extended`.
fn colour(s: &mut String, c: Color, low: u8, high: u8, extended: u8) {
    match c {
        Color::Default => {}
        Color::Idx(n) if n < 8 => s.push_str(&format!(";{}", low + n)),
        Color::Idx(n) if n < 16 => s.push_str(&format!(";{}", high + n - 8)),
        Color::Idx(n) => s.push_str(&format!(";{extended};5;{n}")),
        Color::Rgb(r, g, b) => s.push_str(&format!(";{extended};2;{r};{g};{b}")),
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
            out.push_str(&next.escape());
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
