//! The functions the facade and the dashboard server call that no other test of the crate names (native-core CORE-LAY-003,
//! CORE-PAR-002): each behavior a wrapper exposes is a public function here, with a test.
use cohost_config::json_api::{section_exists, unit_settings, unknown_keys_of_config};
use cohost_config::paths::{
    config_dir, config_dir_arg, config_dir_in, data_dir, data_dir_in, home_dir_of,
    user_database_home,
};
use cohost_config::units::{UNIT_SETTINGS, units_reading_section};
use serde_json::{Value, json};
use std::path::Path;

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

// @spec CORE-LAY-003, CORE-PAR-002
#[test]
fn the_directories_of_the_running_process_are_the_pure_functions_over_its_arguments_environment_and_working_directory()
 {
    let cwd = std::env::current_dir().unwrap();
    let test_env = var("COHOST_TEST_ENV").is_some_and(|v| !v.is_empty());
    let args = vec![
        "--config-dir".to_string(),
        "/somewhere/settings".to_string(),
    ];
    assert_eq!(config_dir(&args).unwrap(), Path::new("/somewhere/settings"));
    assert_eq!(
        config_dir(&[]).unwrap(),
        config_dir_in(
            config_dir_arg(&[]).unwrap().as_deref(),
            test_env,
            var("CONFIG_DIR").as_deref(),
            &cwd
        )
    );
    assert_eq!(
        config_dir(&["--config-dir".to_string()]).unwrap_err().kind,
        config_dir_arg(&["--config-dir".to_string()])
            .unwrap_err()
            .kind
    );
    assert_eq!(
        data_dir().unwrap(),
        data_dir_in(
            test_env,
            var("COHOST_DATA_DIR").as_deref(),
            var("XDG_DATA_HOME").as_deref(),
            home_dir_of(var("HOME").as_deref(), user_database_home()).as_deref(),
            &cwd
        )
        .unwrap()
    );
}

// @spec CORE-LAY-003
#[test]
fn the_unit_declarations_cross_as_json_and_a_section_names_the_units_that_read_it() {
    let units: Value = serde_json::from_str(&unit_settings()).unwrap();
    let units = units.as_array().unwrap();
    assert_eq!(units.len(), UNIT_SETTINGS.len());
    for (json, unit) in units.iter().zip(UNIT_SETTINGS) {
        assert_eq!(json["id"], unit.id);
        assert_eq!(json["config"], json!(unit.config));
    }
    let readers = units_reading_section("logging");
    assert!(!readers.is_empty());
    for unit in UNIT_SETTINGS {
        assert_eq!(
            readers.contains(&unit.id),
            unit.config.contains(&"logging"),
            "{}",
            unit.id
        );
    }
    assert_eq!(units_reading_section("no.such.section"), Vec::<&str>::new());
}

// @spec CORE-LAY-003
#[test]
fn a_section_exists_when_the_schema_has_it_and_the_unknown_keys_of_a_tree_are_its_dotted_paths() {
    assert!(section_exists(""));
    assert!(section_exists("logging"));
    assert!(section_exists("brain.salience"));
    assert!(!section_exists("brain.nothing"));
    assert!(!section_exists("nothing"));
    let unknown = unknown_keys_of_config(
        &json!({"logging": {"level": "info", "stray": 1}, "extra": {"a": 1}}).to_string(),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&unknown).unwrap(),
        json!(["logging.stray", "extra"])
    );
    assert_eq!(unknown_keys_of_config("{}").unwrap(), "[]");
    assert!(unknown_keys_of_config("{not json").is_err());
}
