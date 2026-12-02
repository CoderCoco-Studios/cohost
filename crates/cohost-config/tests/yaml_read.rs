//! The reading rules of the YAML reader (native-core design, "Reading rules of the config crate") that the comparison with
//! the YAML package in `packages/config/test/native-yaml.test.ts` does not hold: whole numbers wider than 64 bits, characters
//! outside the Basic Multilingual Plane, and the readings the crate fixes for itself.
use cohost_config::pipeline::parse_config_text;
use cohost_config::yaml::parse_yaml;
use serde_json::{Map, Value, json};

/// The escapes of the two halves of U+1F600 as a JSON writer with ASCII-only output writes them.
const HIGH: &str = r"\ud83d";
const LOW: &str = r"\ude00";
const FACE: &str = "\u{1F600}";

fn read(text: &str) -> Value {
    parse_yaml(text).unwrap_or_else(|e| panic!("{text:?}: {}", e.message()))
}

fn refusal(text: &str) -> String {
    parse_yaml(text)
        .expect_err("the text must be refused")
        .message()
}

// @spec CORE-SCH-001
#[test]
fn a_whole_number_wider_than_64_bits_is_read_as_the_nearest_number() {
    for (text, expected) in [
        ("12345678901234567890123", 12345678901234567890123.0),
        ("18446744073709551616", 18446744073709551616.0),
        ("100000000000000000000", 1e20),
        ("-9223372036854775809", -9223372036854775809.0),
        ("-12345678901234567890123", -12345678901234567890123.0),
        ("0x10000000000000000", 18446744073709551616.0),
        ("0o7777777777777777777777777", 37778931862957161709567.0),
        (
            "340282366920938463463374607431768211456",
            340282366920938463463374607431768211456.0,
        ),
    ] {
        assert_eq!(
            read(&format!("a: {text}\n")),
            json!({ "a": expected }),
            "{text}"
        );
        assert_eq!(read(&format!("- {text}\n")), json!([expected]), "{text}");
        assert_eq!(read(text), json!(expected), "{text}");
    }
    // The widest numbers 64 bits hold stay exact.
    assert_eq!(
        read("a: 18446744073709551615\nb: -9223372036854775808\n"),
        json!({"a": u64::MAX, "b": i64::MIN})
    );
}

// @spec CFG-SCH-040
#[test]
fn a_discord_id_written_as_a_number_of_any_width_is_told_to_be_quoted() {
    let example = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/config.example.yaml"
    ))
    .unwrap();
    for id in [
        "1234567890123456789",
        "18446744073709551615",
        "18446744073709551616",
        "12345678901234567890123",
    ] {
        for key in ["guild_id", "voice_channel_id"] {
            let text =
                example.replacen(&format!("    {key}: \"\""), &format!("    {key}: {id}"), 1);
            assert_ne!(text, example);
            let r = parse_config_text(&text, &Map::new(), &Vec::new());
            assert_eq!(r["kind"], "schema", "{key}: {id}: {r}");
            assert_eq!(
                r["issues"],
                json!([{
                    "path": format!("connections.discord.{key}"),
                    "message": "write the id in quotes: a YAML number cannot hold a 19-digit id without losing digits",
                }]),
                "{key}: {id}"
            );
        }
    }
}

// @spec CORE-SCH-005
#[test]
fn a_whole_number_wider_than_64_bits_fails_a_number_key_by_its_bounds() {
    let example = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/config.example.yaml"
    ))
    .unwrap();
    let text = example.replacen("  num_ctx: ", "  num_ctx: 18446744073709551616 # ", 1);
    assert_ne!(text, example);
    let r = parse_config_text(&text, &Map::new(), &Vec::new());
    assert_eq!(
        r["issues"],
        json!([{"path": "llm.num_ctx", "message": "Too big: expected int to be <=9007199254740991"}]),
        "{r}"
    );
}

// @spec CORE-SCH-001
#[test]
fn a_character_outside_the_basic_plane_is_read_in_every_kind_of_scalar() {
    assert_eq!(read(&format!("a: \"{FACE}\"\n")), json!({ "a": FACE }));
    assert_eq!(read(&format!("a: '{FACE}'\n")), json!({ "a": FACE }));
    assert_eq!(read(&format!("a: {FACE}\n")), json!({ "a": FACE }));
    assert_eq!(
        read(&format!("a: |\n  {FACE}\nb: >\n  {FACE}\n")),
        json!({"a": format!("{FACE}\n"), "b": format!("{FACE}\n")})
    );
    assert_eq!(
        read(&format!("{FACE}: [{FACE}]\n")),
        json!({ FACE: [FACE] })
    );
    assert_eq!(read("a: \"\\U0001F600\"\n"), json!({ "a": FACE }));
}

// @spec CORE-SCH-001
#[test]
fn an_escaped_surrogate_pair_in_a_double_quoted_scalar_is_its_character() {
    assert_eq!(read(&format!("a: \"{HIGH}{LOW}\"\n")), json!({ "a": FACE }));
    assert_eq!(
        read(&format!(
            "a: \"{}{}\"\n",
            HIGH.to_uppercase().replace("\\U", "\\u"),
            LOW.to_uppercase().replace("\\U", "\\u")
        )),
        json!({ "a": FACE })
    );
    // Several in one scalar, several scalars, a key, a flow list, and text around them.
    assert_eq!(
        read(&format!(
            "a: \"x{HIGH}{LOW}y{HIGH}{LOW}\"\n\"{HIGH}{LOW}\": [\"{HIGH}{LOW}\", \"é{HIGH}{LOW}\"]\nc: \"multi\n  line {HIGH}{LOW}\"\n"
        )),
        json!({"a": format!("x{FACE}y{FACE}"), FACE: [FACE, format!("é{FACE}")], "c": format!("multi line {FACE}")})
    );
    // An escaped backslash before the `u` makes it text, and so does any scalar that is not double-quoted.
    assert_eq!(
        read(&format!("a: \"\\{HIGH}\\{LOW}\"\n")),
        json!({"a": format!("{HIGH}{LOW}")})
    );
    // An escaped quote or backslash between two pairs does not end the scalar.
    assert_eq!(
        read(&format!(
            "a: \"{HIGH}{LOW}\\\"{HIGH}{LOW}\\\\{HIGH}{LOW}\"\n"
        )),
        json!({"a": format!("{FACE}\"{FACE}\\{FACE}")})
    );
    assert_eq!(
        read(&format!(
            "a: \"{HIGH}{LOW}\"\nb: '{HIGH}{LOW}'\nc: {HIGH}{LOW}\nd: |\n  {HIGH}{LOW}\n"
        )),
        json!({"a": FACE, "b": format!("{HIGH}{LOW}"), "c": format!("{HIGH}{LOW}"), "d": format!("{HIGH}{LOW}\n")})
    );
    // After a byte order mark, and after other line breaks.
    assert_eq!(
        read(&format!("\u{feff}a: \"{HIGH}{LOW}\"\n")),
        json!({ "a": FACE })
    );
    assert_eq!(
        read(&format!("a: 1\r\nb: \"{HIGH}{LOW}\"\r\n")),
        json!({"a": 1, "b": FACE})
    );
}

// @spec CORE-SCH-001
#[test]
fn half_a_surrogate_pair_is_refused_at_its_place() {
    assert_eq!(
        refusal(&format!("a: \"{HIGH}\"\n")),
        "not valid YAML at line 1, column 7"
    );
    assert_eq!(
        refusal(&format!("a: \"{LOW}{HIGH}\"\n")),
        "not valid YAML at line 1, column 7"
    );
    assert_eq!(
        refusal(&format!("a: \"{HIGH}x{LOW}\"\n")),
        "not valid YAML at line 1, column 7"
    );
    // A pair before the fault leaves the fault's place as it is in the text.
    assert_eq!(
        refusal(&format!("a: 1\nb: \"{HIGH}{LOW} {HIGH}\"\n")),
        "not valid YAML at line 2, column 20"
    );
    assert_eq!(
        refusal(&format!("a: \"{HIGH}{LOW}\"\nb: \"{HIGH}{LOW}\", [\n")),
        refusal("a: \"............\"\nb: \"............\", [\n")
    );
}

// @spec CORE-SCH-001
#[test]
fn a_binary_or_signed_radix_number_is_a_number() {
    assert_eq!(
        read("a: 0b1\nb: -0x1F\nc: +0x1F\nd: -0o17\ne: 0b101\n"),
        json!({"a": 1, "b": -31, "c": 31, "d": -15, "e": 5})
    );
}

// @spec CORE-SCH-001
#[test]
fn a_null_key_is_the_key_named_null() {
    assert_eq!(read("~: 1\n"), json!({"null": 1}));
    assert_eq!(read("null: 1\n"), json!({"null": 1}));
}

// @spec CORE-SCH-001
#[test]
fn a_block_scalar_that_ends_the_text_without_a_line_break_has_none() {
    assert_eq!(read("a: |\n  x"), json!({"a": "x"}));
    assert_eq!(read("a: |\n  x\n"), json!({"a": "x\n"}));
    assert_eq!(read("a: >\n  x"), json!({"a": "x"}));
}

// @spec CORE-SCH-001
#[test]
fn a_key_written_twice_or_a_key_that_is_no_scalar_is_refused() {
    assert_eq!(
        refusal("a: 1\na: 2\n"),
        "not valid YAML at line 1, column 1"
    );
    assert_eq!(
        refusal("1: a\n0x1: b\n"),
        "not valid YAML at line 1, column 1"
    );
    assert_eq!(
        refusal("? [a, b]\n: 1\n"),
        "not valid YAML at line 1, column 3"
    );
    // A number and the text of that number are two keys, and the later one is kept.
    assert_eq!(read("1: a\n'1': b\n"), json!({"1": "b"}));
    assert_eq!(
        read("1.5: a\ntrue: b\nx: !t 1\ny: !t [1]\n"),
        json!({"1.5": "a", "true": "b", "x": 1, "y": [1]})
    );
}
