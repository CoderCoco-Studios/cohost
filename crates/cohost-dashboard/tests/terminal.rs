//! The build log's terminal model (DSRV-TERM-001 to -007): what it acts on, what it ignores, its bounds and the shape of its
//! serialisation. Equivalence with xterm.js is held by the differential test `services/dashboard/test/build-terminal-diff.test.ts`
//! over `golden/terminal-cases.json` (`terminal_golden.rs` holds this crate to the file).
use cohost_dashboard::terminal::{BuildScreen, COLS, ROWS, SCROLLBACK};

const END: &str = "\x1b[0m";

/// The serialisation of a terminal that was written `data`.
fn shown(data: &str) -> String {
    let mut t = BuildScreen::new();
    t.write(data);
    t.serialise()
}

/// What a serialisation ends with on a screen of empty rows below the `rows_used` first: the separators of the empty rows, the reset
/// and the cursor's position.
fn tail(rows_used: usize, cursor: &str) -> String {
    format!("{}{END}{cursor}", "\r\n".repeat(ROWS as usize - rows_used))
}

// @spec DSRV-TERM-001
#[test]
fn the_terminal_is_120_columns_by_20_rows_with_5000_rows_of_scrollback() {
    assert_eq!((COLS, ROWS, SCROLLBACK), (120, 20, 5000));
    let mut t = BuildScreen::new();
    assert_eq!(t.scrollback_rows(), 0);
    assert_eq!(
        t.serialise(),
        format!("{}{END}\x1b[1;1H", "\r\n".repeat(19))
    );
}

// @spec DSRV-TERM-002, DSRV-TERM-005
#[test]
fn text_lands_at_the_cursor_and_the_cursor_is_where_the_serialisation_leaves_it() {
    assert_eq!(
        shown("hello\r\nworld"),
        format!("hello\r\nworld{}", tail(2, "\x1b[2;6H"))
    );
}

// @spec DSRV-TERM-002, DSRV-TERM-005
#[test]
fn a_line_past_the_120th_column_wraps_and_the_wrapped_rows_are_joined_without_a_line_break() {
    let long = "a".repeat(130);
    assert_eq!(shown(&long), format!("{long}{}", tail(2, "\x1b[2;11H")));
    // Exactly 120 columns and a line break is a line of its own, not a wrapped one.
    let full = "b".repeat(120);
    assert_eq!(
        shown(&format!("{full}\r\nnext")),
        format!("{full}\r\nnext{}", tail(2, "\x1b[2;5H"))
    );
}

// @spec DSRV-TERM-002
#[test]
fn a_wide_character_takes_two_cells_and_one_that_does_not_fit_the_last_column_wraps() {
    assert_eq!(shown("日本x"), format!("日本x{}", tail(1, "\x1b[1;6H")));
    // The crate, like tmux, does not mark the row it left a blank last cell on as wrapped: the serialisation breaks the line there.
    let edge = "a".repeat(119);
    assert_eq!(
        shown(&format!("{edge}日")),
        format!("{edge}\r\n日{}", tail(2, "\x1b[2;3H"))
    );
}

// @spec DSRV-TERM-002
#[test]
fn a_combining_mark_stays_in_its_base_characters_cell() {
    assert_eq!(
        shown("e\u{301}x"),
        format!("e\u{301}x{}", tail(1, "\x1b[1;3H"))
    );
}

// @spec DSRV-TERM-002
#[test]
fn a_tab_moves_to_the_next_multiple_of_8_columns() {
    assert_eq!(
        shown("a\tb"),
        format!("a{}b{}", " ".repeat(7), tail(1, "\x1b[1;10H"))
    );
    assert_eq!(
        shown("abcdefgh\ti"),
        format!("abcdefgh{}i{}", " ".repeat(8), tail(1, "\x1b[1;18H"))
    );
}

// @spec DSRV-TERM-002
#[test]
fn cursor_up_and_erase_below_redraw_the_lines_the_renderer_drew_before() {
    assert_eq!(
        shown("one\r\ntwo\r\n\x1b[2A\r\x1b[Jthree\r\n"),
        format!("three{}", tail(1, "\x1b[2;1H"))
    );
}

// @spec DSRV-TERM-002, DSRV-TERM-004, DSRV-TERM-005
#[test]
fn each_cell_carries_the_shortest_escape_that_changes_the_attributes_of_the_cell_before() {
    // From the default attributes: only what is set.
    assert_eq!(
        shown("\x1b[1;32mhi\x1b[0m there"),
        format!("\x1b[1;32mhi{END} there{}", tail(1, "\x1b[1;9H"))
    );
    assert_eq!(
        shown("\x1b[3;4;7mx"),
        format!("\x1b[3;4;7mx{END}{}", tail(1, "\x1b[1;2H"))
    );
    assert_eq!(
        shown("\x1b[38;5;196mA\x1b[91mB\x1b[0m\x1b[48;2;1;2;3mC\x1b[0m"),
        format!(
            "\x1b[38;5;196mA\x1b[91mB\x1b[0;48;2;1;2;3mC{END}{}",
            tail(1, "\x1b[1;4H")
        )
    );
    assert_eq!(
        shown("\x1b[2mdim\x1b[0m"),
        format!("\x1b[2mdim{END}{}", tail(1, "\x1b[1;4H"))
    );
}

// @spec DSRV-TERM-005
#[test]
fn an_attribute_is_changed_alone_and_the_attributes_are_reset_when_that_is_shorter() {
    // Added or changed alone.
    assert_eq!(shown("\x1b[1mA\x1b[3mB").split(END).next().unwrap(), "\x1b[1mA\x1b[3mB");
    assert_eq!(shown("\x1b[31mA\x1b[32mB").split(END).next().unwrap(), "\x1b[31mA\x1b[32mB");
    assert_eq!(
        shown("\x1b[1;3mA\x1b[23mB").split(END).next().unwrap(),
        "\x1b[1;3mA\x1b[23mB"
    );
    assert_eq!(
        shown("\x1b[4;7;1mA\x1b[24mB\x1b[27mC").split(END).next().unwrap(),
        "\x1b[1;4;7mA\x1b[24mB\x1b[27mC"
    );
    assert_eq!(
        shown("\x1b[31;42;1mA\x1b[39mB\x1b[49mC").split(END).next().unwrap(),
        "\x1b[1;31;42mA\x1b[39mB\x1b[49mC"
    );
    assert_eq!(
        shown("\x1b[1;4mA\x1b[22mB").split(END).next().unwrap(),
        "\x1b[1;4mA\x1b[22mB"
    );
    // Bold and dim are cleared together by 22: moving from one to the other is a reset and the attribute, which is the shorter.
    assert_eq!(shown("\x1b[1mA\x1b[2mB").split(END).next().unwrap(), "\x1b[1mA\x1b[0;2mB");
    // Several to clear: the reset and what stays is shorter than each one's off code.
    assert_eq!(
        shown("\x1b[3;4;31mA\x1b[0;4mB").split(END).next().unwrap(),
        "\x1b[3;4;31mA\x1b[0;4mB"
    );
    // Back to the default attributes: the reset.
    assert_eq!(shown("\x1b[1;31mA\x1b[0mB").split(END).next().unwrap(), "\x1b[1;31mA");
}

// @spec DSRV-TERM-004
#[test]
fn blink_invisible_strikethrough_and_overline_are_not_held() {
    assert_eq!(
        shown("\x1b[5;8;9;53mx"),
        format!("x{}", tail(1, "\x1b[1;2H"))
    );
}

// @spec DSRV-TERM-005
#[test]
fn a_row_that_ends_in_attributes_resets_them_before_its_line_break() {
    assert_eq!(
        shown("\x1b[41mred\r\n\x1b[0mplain"),
        format!("\x1b[41mred{END}\r\nplain{}", tail(2, "\x1b[2;6H"))
    );
}

// @spec DSRV-TERM-005
#[test]
fn the_scrollback_rows_come_first_oldest_first_and_then_the_screen() {
    let mut t = BuildScreen::new();
    for i in 0..30 {
        t.write(&format!("l{i}\r\n"));
    }
    assert_eq!(t.scrollback_rows(), 11);
    let text: String = (0..30).map(|i| format!("l{i}\r\n")).collect();
    assert_eq!(t.serialise(), format!("{text}{END}\x1b[20;1H"));
}

// @spec DSRV-TERM-003
#[test]
fn only_the_newest_scrollback_rows_are_kept_however_many_are_written() {
    let mut t = BuildScreen::with_scrollback(50);
    for i in 0..6000 {
        t.write(&format!("r{i}\r\n"));
    }
    assert_eq!(t.scrollback_rows(), 50);
    let out = t.serialise();
    let rows: Vec<&str> = out.split("\r\n").collect();
    assert_eq!(rows.len(), 70);
    assert_eq!(rows[0], "r5931");
    assert_eq!(rows[68], "r5999");
}

// @spec DSRV-TERM-003
#[test]
fn bytes_it_does_not_act_on_change_nothing_and_never_panic() {
    let mut t = BuildScreen::with_scrollback(100);
    t.write("before\r\n");
    for junk in [
        "\x1b]0;a title that never ends",
        "\x1b[",
        "\x1b[99999999999A",
        "\x1b[999999999;999999999H",
        "\x1b[?1049h",
        "\x1b[?1049l",
        "\x1bc",
        "\x1b[3;1;2;3;4;5;6;7;8;9;10;11;12;13;14;15;16;17;18;19;20;21;22;23;24;25;26;27;28;29;30;31;32;33;34;35;36;37;38;39;40;41m",
        "\x07\x08\x0b\x0c\x00\x7f",
        "\x1b[2J\x1b[3J\x1b[K\x1b[10;5r",
    ] {
        t.write(junk);
    }
    t.write_bytes(&[0xff, 0xfe, 0xc3, 0x28, 0xe2, 0x82]);
    t.write_bytes(&vec![b'x'; 1 << 20]);
    assert!(t.scrollback_rows() <= 100);
    let out = t.serialise();
    assert!(
        out.split("\r\n").count() <= 120,
        "no more rows than the screen and its scrollback"
    );
}

// @spec DSRV-TERM-006
#[test]
fn a_terminal_restored_from_a_serialisation_draws_the_next_frames_where_the_original_does() {
    let live_block =
        |n: usize| -> String { (0..n).map(|i| format!("=> step {i} 0.{n}s\r\n")).collect() };
    let frame_one = format!("\x1b[J{}{}", scroll_lines(0, 25), live_block(3));
    let frame_two = format!("\x1b[3A\r\x1b[J{}{}", scroll_lines(25, 31), live_block(5));
    let frame_three = "\x1b[5A\r\x1b[J\x1b[1;32mFINISHED 1.0s\x1b[0m\r\n".to_string();
    let mut live = BuildScreen::new();
    live.write(&frame_one);
    let mut restored = BuildScreen::new();
    restored.write(&live.serialise());
    assert_eq!(
        restored.serialise(),
        live.serialise(),
        "a serialisation restores to itself"
    );
    for frame in [&frame_two, &frame_three] {
        live.write(frame);
        restored.write(frame);
    }
    assert_eq!(restored.serialise(), live.serialise());
    assert_eq!(restored.scrollback_rows(), live.scrollback_rows());
    assert!(live.serialise().contains("FINISHED"));
}

fn scroll_lines(from: usize, to: usize) -> String {
    (from..to)
        .map(|i| format!("\x1b[90m#{i} \x1b[0mline {i}\x1b[0m\r\n"))
        .collect()
}

// @spec DSRV-TERM-003, DSRV-TERM-005
#[test]
fn a_full_size_terminal_written_6000_coloured_lines_serialises_the_newest_5020_rows_in_a_bounded_time() {
    let mut t = BuildScreen::new();
    for i in 0..6000 {
        t.write(&format!("\x1b[3{}mline {i}\x1b[0m\r\n", 1 + i % 6));
    }
    assert_eq!(t.scrollback_rows(), SCROLLBACK);
    let started = std::time::Instant::now();
    let out = t.serialise();
    let took = started.elapsed();
    eprintln!("serialising a full terminal took {took:?}, {} bytes", out.len());
    let rows: Vec<&str> = out.split("\r\n").collect();
    assert_eq!(rows.len(), SCROLLBACK + ROWS as usize);
    // 6,000 lines leave the screen's last row blank and 19 lines above it: the scrollback holds lines 981 to 5980.
    assert_eq!(rows[0], format!("\x1b[3{}mline 981{END}", 1 + 981 % 6));
    assert_eq!(rows[SCROLLBACK - 1], format!("\x1b[3{}mline 5980{END}", 1 + 5980 % 6));
    assert_eq!(rows[SCROLLBACK + 18], format!("\x1b[3{}mline 5999{END}", 1 + 5999 % 6));
    assert_eq!(rows[SCROLLBACK + 19], format!("{END}\x1b[20;1H"));
    // Only a quadratic walk over the scrollback would take this long.
    assert!(took < std::time::Duration::from_secs(10), "serialising took {took:?}");
}
