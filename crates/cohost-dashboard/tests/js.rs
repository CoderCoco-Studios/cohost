//! JavaScript's whitespace and JSON as the server needs them, held to what Node does: the table of `golden/js-space.mts`, recorded
//! from `String.prototype.trim` and `/\s+/` (DSRV-JS-001, DSRV-JS-002) and `JSON.stringify` (DSRV-RTE-002).
use cohost_dashboard::js;
use serde_json::{Value, json};

fn golden() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/js-space.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn in_ranges(ranges: &[Value], c: char) -> bool {
    ranges
        .iter()
        .any(|r| (r[0].as_u64().unwrap()..=r[1].as_u64().unwrap()).contains(&u64::from(c as u32)))
}

// @spec DSRV-JS-001, DSRV-JS-002
#[test]
fn a_character_is_whitespace_exactly_where_javascript_says_over_every_code_point() {
    let g = golden();
    let ranges = g["whitespace"].as_array().unwrap();
    for c in (0..=0x10_ffffu32).filter_map(char::from_u32) {
        assert_eq!(js::is_space(c), in_ranges(ranges, c), "U+{:04X}", c as u32);
    }
}

// @spec DSRV-JS-001
#[test]
fn feff_is_whitespace_and_the_next_line_character_is_not() {
    assert!(js::is_space('\u{feff}') && !'\u{feff}'.is_whitespace());
    assert!(!js::is_space('\u{85}') && '\u{85}'.is_whitespace());
    assert_eq!(js::trim("\u{feff}a\u{85}"), "a\u{85}");
}

// @spec DSRV-JS-001
#[test]
fn trim_gives_what_string_trim_gives_for_the_recorded_table() {
    for c in golden()["trim"].as_array().unwrap() {
        let input = c["input"].as_str().unwrap();
        assert_eq!(js::trim(input), c["output"].as_str().unwrap(), "{input:?}");
    }
}

// @spec DSRV-JS-002
#[test]
fn split_on_a_run_of_whitespace_gives_what_string_split_gives_for_the_recorded_table() {
    for c in golden()["split"].as_array().unwrap() {
        let input = c["input"].as_str().unwrap();
        let want: Vec<&str> = c["output"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(js::split_whitespace(input), want, "{input:?}");
    }
}

// @spec DSRV-RTE-002
#[test]
fn json_text_is_what_json_stringify_writes() {
    // Integer-like keys first in ascending order, the rest as they came; numbers as `Number::toString`; the escapes of JSON.stringify.
    let v = json!({"b": 1.0, "10": 2, "a": 1e21, "2": 1.5, "s": "\u{7}\"\\\n\u{2028}é😀", "n": null, "list": [0.1, 100000000000000000000.0, -0.0, 1e-7]});
    let want = format!(
        r#"{{"2":1.5,"10":2,"b":1,"a":1e+21,"s":"\u0007\"\\\n{}é😀","n":null,"list":[0.1,100000000000000000000,0,1e-7]}}"#,
        '\u{2028}'
    );
    assert_eq!(js::json_text(&v).unwrap(), want);
}

// @spec DSRV-RTE-002
#[test]
fn json_text_refuses_a_value_nested_deeper_than_the_json_reader_reads() {
    let nested = |levels: usize| (0..levels).fold(json!(1), |inner, _| json!([inner]));
    let deepest = js::json_text(&nested(cohost_dashboard::events::MAX_DEPTH)).unwrap();
    assert!(deepest.starts_with("[[[") && deepest.ends_with("]]]"));
    assert_eq!(
        js::json_text(&nested(cohost_dashboard::events::MAX_DEPTH + 1)),
        Err(js::JsonTextError)
    );
}

// @spec DSRV-JS-001, DSRV-JS-002
#[test]
fn a_text_is_blank_and_collapsed_by_the_code_units_with_a_lone_surrogate_kept() {
    use cohost_dashboard::events::Text;
    let t = |s: &str| Text::from(s);
    assert!(js::is_blank(&t("")));
    assert!(js::is_blank(&t(" \u{a0}\u{feff}\u{2028}\u{3000}\t")));
    assert!(
        !js::is_blank(&t("\u{85}")),
        "U+0085 is not JavaScript whitespace"
    );
    assert!(!js::is_blank(&Text::from_units(vec![0x20, 0xd800])));
    assert_eq!(
        js::collapse_whitespace(&t("  a \u{a0}\u{feff} b\n")),
        t("a b")
    );
    assert_eq!(
        js::collapse_whitespace(&t("\u{85}  \u{85}")),
        t("\u{85} \u{85}")
    );
    assert_eq!(js::collapse_whitespace(&t(" \t ")), t(""));
    let lone = Text::from_units(vec![0x20, 0x61, 0x20, 0x20, 0xd800, 0x20, 0x62, 0x20]);
    assert_eq!(
        js::collapse_whitespace(&lone),
        Text::from_units(vec![0x61, 0x20, 0xd800, 0x20, 0x62])
    );
}
