//! Multi-line strings in the YAML writer: the chomping indicator keeps the trailing newlines (recorded from the `yaml` package).
use cohost_config::yaml::{dump_yaml, parse_yaml};
use serde_json::json;

// @spec CORE-SCH-005, STORE-IO-001
#[test]
fn a_multi_line_string_keeps_its_trailing_newlines_through_a_dump_and_a_parse() {
    for (text, mapped, listed) in [
        (
            "# Ava\nWarm.\n",
            "p: |\n  # Ava\n  Warm.\n",
            "- |\n  # Ava\n  Warm.\n",
        ),
        ("a\nb", "p: |-\n  a\n  b\n", "- |-\n  a\n  b\n"),
        ("a\nb\n\n", "p: |+\n  a\n  b\n\n", "- |+\n  a\n  b\n\n"),
        ("a\n\nb\n", "p: |\n  a\n\n  b\n", "- |\n  a\n\n  b\n"),
    ] {
        assert_eq!(dump_yaml(&json!({"p": text})), mapped, "{text:?}");
        assert_eq!(dump_yaml(&json!([text])), listed, "{text:?}");
        assert_eq!(
            parse_yaml(&dump_yaml(&json!({"p": text}))).unwrap()["p"],
            text
        );
    }
}

// @spec CORE-SCH-005, STORE-IO-001
#[test]
fn a_string_a_block_cannot_carry_back_exactly_is_quoted_and_reads_back_the_same() {
    for text in [
        "  indented\nnext",
        "\ta\nb",
        "a\u{1b}b\nc",
        "a\u{85}b\nc",
        "a\u{2028}b\nc",
        "a\r\nb\r\n",
        "\n",
        "\n\n",
        "plain\ttab\nline",
    ] {
        let doc = dump_yaml(&json!({"p": text, "q": [text]}));
        let back = parse_yaml(&doc).unwrap_or_else(|e| {
            panic!("{text:?} dumped as {doc:?} does not parse: {}", e.message())
        });
        assert_eq!(back["p"], text, "{text:?} via {doc:?}");
        assert_eq!(back["q"][0], text, "{text:?}");
    }
}
