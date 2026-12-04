//! The crate's reader of JSON text it was handed (native-core design, Reading rules of the config crate, Texts): the escape of
//! an unpaired UTF-16 surrogate is read as a marker in the text that holds it, and everything else as `serde_json` reads it.
use cohost_config::json_text::{holds_unpaired_surrogate, parse};
use serde_json::json;

// @spec CORE-BND-001
#[test]
fn the_escape_of_an_unpaired_surrogate_is_read_as_its_marker() {
    let v = parse(r#"{"a":"x\ud83dy","b":["\uDC00"],"c":"\ud83d😀"}"#).unwrap();
    assert_eq!(
        v,
        json!({"a": "x\u{0}surrogate:d83dy", "b": ["\u{0}surrogate:dc00"], "c": "\u{0}surrogate:d83d\u{1F600}"})
    );
    for text in ["x\u{0}surrogate:d83dy", "\u{0}surrogate:dc00"] {
        assert!(holds_unpaired_surrogate(text), "{text:?}");
    }
}

// @spec CORE-BND-001
#[test]
fn a_key_with_the_escape_of_an_unpaired_surrogate_holds_its_marker() {
    let v = parse(r#"{"k\udfff":1}"#).unwrap();
    assert_eq!(v, json!({"k\u{0}surrogate:dfff": 1}));
}

// @spec CORE-BND-001
#[test]
fn a_pair_an_escaped_backslash_and_any_other_text_are_read_as_json_reads_them() {
    let v =
        parse(r#"{"pair":"😀","text":"\\ud83d","raw":"😀 \"q\" é","n":[1,true,null]}"#).unwrap();
    assert_eq!(
        v,
        json!({"pair": "\u{1F600}", "text": "\\ud83d", "raw": "😀 \"q\" é", "n": [1, true, null]})
    );
    for text in ["\u{1F600}", "\\ud83d", "plain", ""] {
        assert!(!holds_unpaired_surrogate(text), "{text:?}");
    }
}

// @spec CORE-BND-001
#[test]
fn text_that_is_not_json_is_still_refused() {
    for text in [
        "",
        "{",
        r#"{"a":"\ud83"}"#,
        r#"{"a":"\uzzzz"}"#,
        r#""\ud83d"#,
    ] {
        assert!(parse(text).is_err(), "{text:?}");
    }
}
