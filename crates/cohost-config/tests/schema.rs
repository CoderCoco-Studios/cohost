//! The settings schema's behavior in Rust, without Node (CORE-SCH-001, CORE-SCH-005, CORE-PAR-002); the comparison with the
//! zod schema it replaces runs in `packages/config/test/native-schema.test.ts`.
use cohost_config::schema::{parse_expression_map_json, parse_section, parse_section_json};
use serde_json::{Value, json};

fn parse(section: &str, input: Value) -> (bool, Value, Vec<String>) {
    let r = parse_section(section, Some(&input)).unwrap();
    (
        r.issues.is_empty(),
        r.value.unwrap_or(Value::Null),
        r.issues
            .iter()
            .map(|i| format!("{:?}: {}", i.path, i.message))
            .collect(),
    )
}

// @spec CFG-SCH-024
#[test]
fn an_empty_string_means_the_default() {
    let (ok, v, _) = parse(
        "cohost",
        json!({"name": "Coco", "streamer": "Chris", "timezone": ""}),
    );
    assert!(ok);
    assert_eq!(v["timezone"], "UTC");
}

// @spec CFG-SCH-002
#[test]
fn a_missing_section_with_a_prefault_takes_every_default() {
    let r = parse_section("viewer_text", None).unwrap();
    assert!(r.issues.is_empty());
    let v = r.value.unwrap();
    assert_eq!(v["max_chars"], 500);
    assert_eq!(v["max_name_chars"], 40);
}

#[test]
fn a_required_section_that_is_missing_is_a_problem() {
    let r = parse_section("cohost", None).unwrap();
    assert_eq!(
        r.issues[0].message,
        "Invalid input: expected object, received undefined"
    );
}

// @spec CFG-SCH-026
#[test]
fn the_two_dashboard_ports_must_differ() {
    let (ok, _, issues) = parse("dashboard", json!({"port": 4000, "lan_port": 4000}));
    assert!(!ok);
    assert!(
        issues[0].contains("must differ from dashboard.port"),
        "{issues:?}"
    );
}

// @spec CFG-SCH-045
#[test]
fn the_window_must_keep_room_for_events_other_than_the_co_hosts_own_lines() {
    let (ok, _, issues) = parse(
        "brain",
        json!({"working_memory_events": 5, "working_memory_own_lines": 5}),
    );
    assert!(!ok);
    assert!(
        issues[0].starts_with(
            "[Key(\"working_memory_own_lines\")]: must be less than brain.working_memory_events (5)"
        ),
        "{issues:?}"
    );
}

// @spec CFG-SCH-056, CFG-SCH-057
#[test]
fn a_blank_voice_resolves_to_the_engines_own() {
    let (_, v, _) = parse("voice", json!({"engine": "pocket", "voice": ""}));
    assert_eq!(v["voice"], "alba");
    let (_, v, _) = parse("voice", json!({"engine": "kokoro", "voice": ""}));
    assert_eq!(v["voice"], "af_heart");
}

// @spec CFG-SCH-048
#[test]
fn chat_sources_default_to_twitch_and_repeat_names_are_read_once() {
    let (_, v, _) = parse("chat", json!({"sources": null}));
    assert_eq!(v["sources"], json!(["twitch"]));
    let (_, v, _) = parse("chat", json!({"sources": ["fake", "twitch", "fake"]}));
    assert_eq!(v["sources"], json!(["fake", "twitch"]));
}

// @spec CFG-SCH-071
#[test]
fn a_lan_entry_that_is_a_zone_scoped_address_is_a_problem_and_not_a_crash() {
    let (ok, _, issues) = parse("network", json!({"lan": ["fe80::1%eth0"]}));
    assert!(!ok);
    assert!(
        issues[0].contains("must be a host name, an IP address"),
        "{issues:?}"
    );
}

#[test]
fn an_unknown_section_is_an_error_of_its_own_kind() {
    let err = parse_section("nope", None).err().unwrap();
    assert_eq!(err.kind, "unknown-section");
}

#[test]
fn the_json_result_has_ok_value_and_issues_with_paths_as_arrays() {
    let text = parse_section_json("viewer_text", r#"{"max_chars": 3}"#).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["issues"][0]["path"], json!(["max_chars"]));
    assert_eq!(v["issues"][0]["code"], "too_small");
}

#[test]
fn text_that_is_not_json_is_an_invalid_json_error() {
    assert_eq!(
        parse_section_json("cohost", "{").err().unwrap().kind,
        "invalid-json"
    );
    assert_eq!(
        parse_expression_map_json("{").err().unwrap().kind,
        "invalid-json"
    );
}

#[test]
fn the_emotion_map_limits_a_browser_expression() {
    let long = "y".repeat(65);
    let text = parse_expression_map_json(&json!({"browser": {"happy": long}}).to_string()).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["issues"][0]["message"], "must be at most 64 characters");
}

fn non_finite(name: &str) -> Value {
    Value::String(format!("\u{0}number:{name}"))
}

/// The problems of the key `key` of `section` when the section holds `value` there, in order, without the key's path.
fn problems_of(section: &str, key: &str, value: Value) -> Vec<String> {
    let (_, _, issues) = parse(section, json!({ key: value }));
    let prefix = format!("[Key({key:?})]: ");
    issues
        .iter()
        .filter_map(|i| i.strip_prefix(&prefix).map(str::to_string))
        .collect()
}

// @spec CORE-SCH-005, CORE-BND-001
#[test]
fn a_number_that_is_not_finite_is_a_problem_of_its_key_under_every_type() {
    for name in ["Infinity", "-Infinity", "NaN"] {
        let cases = [
            ("llm", "temperature", "number"),
            ("vision", "timeout_ms", "number"),
            ("vision", "enabled", "boolean"),
            ("llm", "model", "string"),
            ("chat", "sources", "array"),
            ("tools", "servers", "record"),
            ("vision", "obs", "object"),
        ];
        for (section, key, expected) in cases {
            assert_eq!(
                problems_of(section, key, non_finite(name)),
                [format!(
                    "Invalid input: expected {expected}, received {name}"
                )],
                "{section}.{key}"
            );
        }
    }
}

// @spec CORE-SCH-005, CFG-SCH-040
#[test]
fn a_number_that_is_not_finite_is_a_number_to_the_rules_that_name_one() {
    let (_, _, issues) = parse(
        "connections.discord",
        json!({"guild_id": non_finite("Infinity")}),
    );
    assert!(issues[0].contains("write the id in quotes"), "{issues:?}");
    let (_, _, issues) = parse("tools", json!({"owner_sources": [non_finite("NaN")]}));
    assert!(
        issues[0].ends_with("Invalid input: expected string, received NaN"),
        "{issues:?}"
    );
    let (_, _, issues) = parse("tools", json!({"mode": non_finite("Infinity")}));
    assert!(issues[0].contains("Invalid option"), "{issues:?}");
    // A key that takes any empty value as its default takes NaN as one, and no other number that is not finite.
    assert!(problems_of("llm", "provider", non_finite("NaN")).is_empty());
    assert_eq!(
        problems_of("llm", "provider", non_finite("Infinity")).len(),
        1
    );
}

// @spec CORE-SCH-005
#[test]
fn a_whole_number_key_refuses_a_value_outside_the_safe_range_before_its_own_bounds() {
    let big = "Too big: expected int to be <=9007199254740991";
    let small = "Too small: expected int to be >=-9007199254740991";
    assert!(problems_of("tools", "catalog_ms", json!(9007199254740991u64)).is_empty());
    assert_eq!(
        problems_of("tools", "catalog_ms", json!(9007199254740992u64)),
        [big]
    );
    assert_eq!(
        problems_of("brain.salience", "reminder_expiry_ms", json!(1e21)),
        [big]
    );
    assert_eq!(
        problems_of("vision", "timeout_ms", json!(-1e300)),
        [small, "Too small: expected number to be >0"]
    );
    assert_eq!(
        problems_of("dashboard", "port", json!(1e300)),
        [big, "Too big: expected number to be <=65535"]
    );
    // A key that is not a whole number has its own bounds only.
    assert_eq!(
        problems_of("llm", "temperature", json!(1e300)),
        ["Too big: expected number to be <=2"]
    );
}

// @spec CORE-SCH-005
#[test]
fn a_number_in_a_message_is_written_as_javascript_writes_it() {
    use cohost_config::schema::engine::fmt_num;
    let cases = [
        (0.0, "0"),
        (-0.0, "0"),
        (5.0, "5"),
        (-1.0, "-1"),
        (1.5, "1.5"),
        (0.1, "0.1"),
        (65535.0, "65535"),
        (9007199254740991.0, "9007199254740991"),
        (1e20, "100000000000000000000"),
        (123456789012345680000.0, "123456789012345680000"),
        (1e21, "1e+21"),
        (-1e300, "-1e+300"),
        (1.5e25, "1.5e+25"),
        (0.000001, "0.000001"),
        (0.00000015, "1.5e-7"),
        (1e-7, "1e-7"),
        (123.456, "123.456"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
        (f64::NAN, "NaN"),
    ];
    for (n, text) in cases {
        assert_eq!(fmt_num(n), text);
    }
    assert_eq!(
        problems_of("brain", "working_memory_own_lines", json!(4)),
        Vec::<String>::new()
    );
    let (_, _, issues) = parse(
        "brain",
        json!({"working_memory_events": -1e300, "working_memory_own_lines": 4}),
    );
    assert!(
        issues
            .iter()
            .any(|i| i.contains("must be less than brain.working_memory_events (-1e+300)")),
        "{issues:?}"
    );
}

fn reflex_ok(pattern: &str) -> bool {
    let (_, _, issues) = parse(
        "brain.salience",
        json!({"reflexes": [{"match": pattern, "say": ["a"]}]}),
    );
    for i in &issues {
        assert!(i.ends_with("not a valid regular expression"), "{issues:?}");
    }
    issues.is_empty()
}

// @spec CFG-SCH-004
#[test]
fn a_reflex_pattern_is_accepted_exactly_when_javascript_compiles_it() {
    // The syntax of other dialects, which `new RegExp(pattern, "i")` refuses.
    for bad in [
        "(?i)hello",
        "(?s).",
        "a++",
        "(?>a)",
        "(?P<n>a)",
        "(?x) a",
        "[",
        "a(",
        "\\",
        "a**",
        "[z-a]",
        "a{3,2}",
        "(?<n>a)\\k<m>",
    ] {
        assert!(!reflex_ok(bad), "{bad} must be refused");
    }
    // What JavaScript compiles, the legacy syntax of a pattern without the `u` flag included.
    for good in [
        "hello",
        "[\\d-a]",
        "\\cA",
        "\\1",
        "\\k<n>",
        "(?<n>a)\\k<n>",
        "(?<=a)b",
        "(?<!a)b",
        "a{",
        "{",
        "]",
        "\\8",
        "\\u",
        "\\p{L}",
        "(?i:a)",
        "\u{1F600}",
    ] {
        assert!(reflex_ok(good), "{good} must be accepted");
    }
}

// @spec CFG-SCH-004
#[test]
fn a_reflex_pattern_is_read_as_javascript_reads_one_without_the_u_flag() {
    // `\u{41}` is 41 times the letter u, so a quantifier after it is a second quantifier; a lazy mark is not.
    assert!(reflex_ok("\\u{41}"));
    assert!(reflex_ok("\\u{41}?"));
    assert!(!reflex_ok("\\u{41}+"));
    assert!(!reflex_ok("[\\u{41}-a]"));
    // A quantifier cannot follow a word boundary; a brace that is no quantifier is text.
    for bad in ["\\b*", "\\b+", "\\B?", "\\b{1}", "\\B{1,}", "\\b{1,2}"] {
        assert!(!reflex_ok(bad), "{bad} must be refused");
    }
    for good in ["\\b{", "\\b{a}", "[\\b*]", "\\\\b*", "\\b"] {
        assert!(reflex_ok(good), "{good} must be accepted");
    }
    // An astral character is two code units: a class range from one to another is out of order.
    assert!(!reflex_ok("[\u{1F600}-\u{1F601}]"));
}

/// The problems of a reflex whose `match` is `pattern`, as the operator reads them.
fn reflex_problems(pattern: &str) -> Vec<String> {
    let input = json!({"reflexes": [{"match": pattern, "say": ["a"]}]});
    let r = parse_section("brain.salience", Some(&input)).unwrap();
    r.issues.iter().map(|i| i.message.clone()).collect()
}

const TOO_LONG: &str = "must be at most 4096 UTF-16 code units long";
const TOO_DEEP: &str = "must not nest groups more than 255 deep";
const NOT_A_PATTERN: &str = "not a valid regular expression";

// @spec CFG-SCH-118
#[test]
fn a_reflex_pattern_longer_than_4096_code_units_is_refused_as_too_long() {
    for at_the_limit in [
        "a".repeat(4096),
        "a|".repeat(2048),
        "\\u{41}".repeat(682) + "aaaa",
        // A character outside the basic plane is two code units.
        "\u{1F600}".repeat(2048),
    ] {
        assert_eq!(at_the_limit.encode_utf16().count(), 4096);
        assert_eq!(reflex_problems(&at_the_limit), [] as [&str; 0]);
    }
    for past_it in [
        "a".repeat(4097),
        "a|".repeat(2048) + "a",
        "\u{1F600}".repeat(2048) + "a",
        "a".repeat(100_000),
    ] {
        assert_eq!(reflex_problems(&past_it), [TOO_LONG]);
    }
    // The length is the problem named, whatever else the pattern holds.
    assert_eq!(reflex_problems(&"(".repeat(4097)), [TOO_LONG]);
    assert_eq!(reflex_problems(&"\\u{41}".repeat(683)), [TOO_LONG]);
    // A pattern at the limit that is no pattern is refused as one.
    assert_eq!(
        reflex_problems(&("[".to_string() + &"a".repeat(4095))),
        [NOT_A_PATTERN]
    );
}

// @spec CFG-SCH-119
#[test]
fn a_reflex_pattern_with_groups_more_than_255_deep_is_refused_as_too_deep() {
    let nested = |open: &str, depth: usize| format!("{}a{}", open.repeat(depth), ")".repeat(depth));
    for open in ["(", "(?:", "(?=", "(?!", "(?<=", "(?<!", "(?i:"] {
        assert_eq!(
            reflex_problems(&nested(open, 255)),
            [] as [&str; 0],
            "{open}"
        );
        assert_eq!(reflex_problems(&nested(open, 256)), [TOO_DEEP], "{open}");
        assert_eq!(reflex_problems(&nested(open, 300)), [TOO_DEEP], "{open}");
    }
    // Kinds of group mixed, and named groups.
    let named = |depth: usize| {
        let open: String = (0..depth).map(|i| format!("(?<n{i}>")).collect();
        format!("{open}a{}", ")".repeat(depth))
    };
    assert_eq!(reflex_problems(&named(255)), [] as [&str; 0]);
    assert_eq!(reflex_problems(&named(256)), [TOO_DEEP]);
    let mixed = |pairs: usize| format!("{}a{}", "(?:(".repeat(pairs), ")".repeat(2 * pairs));
    assert_eq!(
        reflex_problems(&format!("({})", mixed(127))),
        [] as [&str; 0]
    );
    assert_eq!(reflex_problems(&mixed(128)), [TOO_DEEP]);
    // Groups side by side are not nested, and a parenthesis that is escaped or in a class opens no group.
    assert_eq!(reflex_problems(&"(a)".repeat(1000)), [] as [&str; 0]);
    assert_eq!(reflex_problems(&"\\(".repeat(300)), [] as [&str; 0]);
    assert_eq!(
        reflex_problems(&format!("[{}]", "(".repeat(300))),
        [] as [&str; 0]
    );
    assert_eq!(
        reflex_problems(&format!("{}[(]\\(a{}", "(".repeat(255), ")".repeat(255))),
        [] as [&str; 0]
    );
    // The depth is the problem named, whatever else the pattern holds; a pattern at the limit that is no pattern is
    // refused as one.
    assert_eq!(reflex_problems(&"(".repeat(256)), [TOO_DEEP]);
    assert_eq!(reflex_problems(&"(".repeat(255)), [NOT_A_PATTERN]);
}

/// A section given as JSON text, where the escape of an unpaired surrogate can be written: the problems as (path, message).
fn text_problems(section: &str, json: &str) -> Vec<(Value, String)> {
    let out: Value = serde_json::from_str(&parse_section_json(section, json).unwrap()).unwrap();
    out["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["path"].clone(),
                i["message"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

const UNPAIRED: &str = "holds an unpaired UTF-16 surrogate, which is not valid text";

// @spec CFG-SCH-120
#[test]
fn a_text_with_an_unpaired_surrogate_is_one_problem_of_its_key() {
    // A plain text, a text with a default, one with a pattern, one with a length bound and a list entry.
    assert_eq!(
        text_problems("cohost", r#"{"name":"a\ud83d","streamer":"x"}"#),
        [(json!(["name"]), UNPAIRED.to_string())]
    );
    assert_eq!(
        text_problems(
            "cohost",
            r#"{"name":"a","streamer":"x","timezone":"\udc00"}"#
        ),
        [(json!(["timezone"]), UNPAIRED.to_string())]
    );
    assert_eq!(
        text_problems("renderer", r#"{"model":"a\ud83d.vrm"}"#),
        [(json!(["model"]), UNPAIRED.to_string())]
    );
    assert_eq!(
        text_problems("dashboard", r#"{"allowed_hosts":["ok","\ud83d"]}"#),
        [(json!(["allowed_hosts", 1]), UNPAIRED.to_string())]
    );
    assert_eq!(
        text_problems("chat", r#"{"ignore_users":["\ud83d😀"]}"#),
        [(json!(["ignore_users", 0]), UNPAIRED.to_string())]
    );
}

// @spec CFG-SCH-120
#[test]
fn a_text_with_an_unpaired_surrogate_runs_no_rule_of_the_object_that_holds_it() {
    // `voice.voice` is judged by a rule of the `voice` object, which would call this one a bad Kokoro voice name.
    assert_eq!(
        text_problems("voice", r#"{"engine":"kokoro","voice":"af\ud83d"}"#),
        [(json!(["voice"]), UNPAIRED.to_string())]
    );
}

// @spec CFG-SCH-120
#[test]
fn a_text_whose_surrogates_are_paired_is_judged_by_its_own_rules() {
    assert_eq!(
        text_problems("cohost", r#"{"name":"a😀","streamer":"😀"}"#),
        []
    );
    assert_eq!(text_problems("renderer", r#"{"model":"a😀.vrm"}"#).len(), 1);
}

// @spec CFG-SCH-121
#[test]
fn a_key_of_a_map_with_an_unpaired_surrogate_is_an_invalid_key() {
    let key = |k: &str| json!([format!("{k}\u{0}surrogate:d83d")]);
    let issues = text_problems(
        "tools",
        r#"{"servers":{"a\ud83d":{"url":"http://h"}},"allow":{"t\ud83d":{}}}"#,
    );
    assert_eq!(
        issues,
        [
            (
                json!(["servers", "a\u{0}surrogate:d83d"]),
                "Invalid key in record".to_string()
            ),
            (
                json!(["allow", "t\u{0}surrogate:d83d"]),
                "Invalid key in record".to_string()
            ),
        ]
    );
    let map = |json: &str| -> Vec<(Value, String)> {
        let out: Value = serde_json::from_str(&parse_expression_map_json(json).unwrap()).unwrap();
        out["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["path"].clone(),
                    i["message"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    assert_eq!(
        map(r#"{"d\ud83d":{}}"#),
        [(key("d"), "Invalid key in record".to_string())]
    );
    assert_eq!(
        map(r#"{"vmc":{"gestures":{"g\ud83d":"x"}}}"#),
        [(
            json!(["vmc", "gestures", "g\u{0}surrogate:d83d"]),
            "Invalid key in record".to_string()
        )]
    );
    assert_eq!(
        map(r#"{"vmc":{"h\ud83d":"x","happy":"y"}}"#),
        [(json!(["vmc", "h\u{0}surrogate:d83d"]), UNPAIRED.to_string())]
    );
    // The value's problem stops the rule that reads the names, as a value of the wrong type does.
    assert_eq!(
        map(r#"{"vmc":{"h\ud83d":"x","happy":"y\udc00"}}"#),
        [(json!(["vmc", "happy"]), UNPAIRED.to_string())]
    );
}

// @spec CFG-SCH-122
#[test]
fn the_desktop_audio_section_is_optional_and_refuses_a_device_that_cannot_be_an_argument() {
    let r = parse_section("desktop_audio", None).unwrap();
    assert!(r.issues.is_empty());
    assert_eq!(r.value.unwrap(), json!({"autostart": false, "device": ""}));
    let (ok, v, _) = parse(
        "desktop_audio",
        json!({"autostart": true, "device": "alsa_output.pci.monitor"}),
    );
    assert!(ok);
    assert_eq!(
        v,
        json!({"autostart": true, "device": "alsa_output.pci.monitor"})
    );
    for bad in ["a\nb".to_string(), "a\0b".into(), "d".repeat(257)] {
        let (ok, _, issues) = parse("desktop_audio", json!({ "device": bad }));
        assert!(!ok, "{bad:?}");
        assert!(issues[0].contains("device"), "{issues:?}");
    }
    assert!(parse("desktop_audio", json!({"device": "d".repeat(256)})).0);
}
