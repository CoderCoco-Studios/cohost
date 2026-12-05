//! The YAML writer against the YAML reader: a value written by `dump_yaml` is read back by `parse_yaml` as the same value.
use cohost_config::yaml::{dump_yaml, parse_yaml};
use serde_json::{Value, json};

/// A string at each place the writer puts one: the document root, a map value, a list entry, a key, and nested in both.
fn placed(text: &str) -> Vec<Value> {
    vec![
        json!(text),
        json!({ "p": text }),
        json!([text]),
        json!({ text: 1 }),
        json!({ "a": [{ "k": text, text: [text, "z"] }], "b": text }),
    ]
}

/// The first place `text` does not come back from, with the document written for it.
fn lost(text: &str) -> Option<String> {
    placed(text).into_iter().find_map(|value| {
        let doc = dump_yaml(&value);
        match parse_yaml(&doc) {
            Ok(back) if back == value => None,
            Ok(back) => Some(format!("{text:?} written {doc:?} reads back {back}")),
            Err(e) => Some(format!("{text:?} written {doc:?}: {}", e.message())),
        }
    })
}

// @spec MOD-CFG-004
#[test]
fn a_string_the_reader_would_take_for_something_else_is_written_so_it_reads_back_as_itself() {
    let texts = [
        // A `#` after a tab starts a comment, as one after a space does.
        "a\t#b",
        "a \t# b",
        // A `-`, `?` or `:` before a tab is the indicator it is before a space.
        "-\t|",
        "?\tx",
        ":\tx",
        "a:\tb",
        // Whole numbers in each radix the reader takes, with and without a sign.
        "0b11",
        "+0b11",
        "-0b11",
        "0o17",
        "+0o17",
        "-0o17",
        "0x1F",
        "+0x1F",
        "-0x1F",
        // Document markers, alone and before a space, a tab or a line break.
        "---",
        "...",
        "--- x",
        "... x",
        "---\tx",
        "---\nx",
        "...\nx",
        // A byte order mark at the start.
        "\u{feff}",
        "\u{feff}a",
        "\u{feff}a\nb",
        // A multi-line string, whose lines at the document root would read as a marker, a comment or a second value.
        "a\n---\nb",
        "a\n...\nb",
        "a\n--- b\nc",
        "a\n---",
        "#x\ny",
        "a\n#x",
        "trail \nb",
        "a\ttab\nb",
        "a\nb",
    ];
    let failures: Vec<String> = texts.iter().filter_map(|t| lost(t)).collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A repeatable stream of numbers (SplitMix64), so a failure names a string the next run generates again.
struct Stream(u64);

impl Stream {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The pieces generated strings are made of: every character YAML gives a meaning to, the words and number forms the reader
/// resolves, and ordinary text around them.
const PIECES: &[&str] = &[
    "a",
    "b",
    "e",
    "E",
    "f",
    "o",
    "x",
    "z",
    "A",
    "F",
    "0",
    "1",
    "7",
    "9",
    "_",
    " ",
    " ",
    "\t",
    "\n",
    "\n",
    "#",
    ":",
    "-",
    ".",
    ",",
    "+",
    "?",
    "!",
    "&",
    "*",
    "|",
    ">",
    "<",
    "=",
    "%",
    "@",
    "`",
    "~",
    "\"",
    "'",
    "\\",
    "[",
    "]",
    "{",
    "}",
    "---",
    "...",
    "<<",
    "null",
    "true",
    "false",
    "inf",
    "nan",
    "0x",
    "0o",
    "0b",
    "é",
    "\u{1F600}",
    "\u{feff}",
    "\u{a0}",
];

/// Whether a literal block that strips its trailing line breaks (`|-`) holds a multi-line `text` exactly: the text ends
/// without a line break, its first line that is not empty starts with neither a space nor a tab, and its only control
/// character is the line break.
fn a_block_holds(text: &str) -> bool {
    let first = text.split('\n').find(|line| !line.is_empty());
    !text.ends_with('\n')
        && first.is_some_and(|line| !line.starts_with([' ', '\t']))
        && !text.chars().any(|c| c.is_control() && c != '\n')
}

// @spec MOD-CFG-004
#[test]
fn generated_strings_read_back_as_themselves_wherever_they_are_written() {
    let mut stream = Stream(0x00C0_4057);
    let mut failures = Vec::new();
    for _ in 0..40_000 {
        let length = 1 + stream.below(8);
        let text: String = (0..length)
            .map(|_| PIECES[stream.below(PIECES.len())])
            .collect();
        if text.contains('\n') && !a_block_holds(&text) {
            continue;
        }
        if let Some(failure) = lost(&text) {
            failures.push(failure);
        }
    }
    let shown: Vec<&str> = failures.iter().take(60).map(String::as_str).collect();
    assert!(
        failures.is_empty(),
        "{} strings do not read back:\n{}",
        failures.len(),
        shown.join("\n")
    );
}

// @spec MOD-CFG-004
#[test]
fn a_multi_line_string_at_the_document_root_is_a_block_indented_by_two_spaces() {
    assert_eq!(dump_yaml(&json!("a\nb")), "|-\n  a\n  b\n");
    assert_eq!(dump_yaml(&json!("a\n---\nb")), "|-\n  a\n  ---\n  b\n");
}
