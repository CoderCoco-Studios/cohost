//! The Tauri configuration and the manifest's feature (DESK-LAY-002, -003, -009, -010, DESK-WV-002, -003, DESK-BLD-002, -012, -030): read from the
//! files, so they run on a host with no WebKitGTK and with no Tauri crate, and a value changed later fails here.
use cohost_desktop::policy::{Policy, configured_content_security_policy};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn config() -> Value {
    let text = std::fs::read_to_string(crate_dir().join("tauri.conf.json"))
        .expect("tauri.conf.json beside Cargo.toml");
    serde_json::from_str(&text).expect("tauri.conf.json is JSON")
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}

// @spec DESK-LAY-010
#[test]
fn the_configuration_is_beside_the_manifest() {
    assert!(crate_dir().join("Cargo.toml").is_file());
    assert!(crate_dir().join("tauri.conf.json").is_file());
}

// @spec DESK-WV-002, DESK-LAY-009
#[test]
fn the_window_is_granted_an_empty_capability_set_and_no_plugin_permission() {
    let conf = config();
    let security = &conf["app"]["security"];
    assert!(
        security["capabilities"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "no capability is named"
    );
    // A capability is a file under `capabilities/` that Tauri reads when none is named: there is none.
    let dir = crate_dir().join("capabilities");
    let files = std::fs::read_dir(&dir)
        .map(|d| d.count())
        .unwrap_or_default();
    assert_eq!(files, 0, "{} holds a capability", dir.display());
    assert!(
        conf.get("plugins")
            .is_none_or(|p| p.as_object().is_some_and(|o| o.is_empty())),
        "no plugin is configured"
    );
    assert!(
        conf["app"]["withGlobalTauri"].as_bool() != Some(true),
        "the page gets no global Tauri object"
    );
    assert!(
        security.get("assetProtocol").is_none()
            && security
                .get("dangerousDisableAssetCspModification")
                .is_none(),
        "no asset protocol is opened to the page"
    );
}

// @spec DESK-WV-002
#[test]
fn the_app_registers_no_command_and_no_plugin_and_has_no_capability_file_acl_manifest_or_build_script()
 {
    let src = crate_dir().join("src");
    let mut files = 0;
    for entry in std::fs::read_dir(&src).unwrap() {
        let path = entry.unwrap().path();
        let text = if path.is_dir() {
            continue;
        } else {
            std::fs::read_to_string(&path).unwrap_or_default()
        };
        files += 1;
        for needle in [
            ["invoke_", "handler"].concat(),
            ["generate_", "handler"].concat(),
            ["tauri::", "command"].concat(),
            ["#[", "command"].concat(),
            [".plug", "in("].concat(),
            ["tauri_plug", "in"].concat(),
        ] {
            assert!(
                !text.contains(&needle),
                "{} holds `{needle}`",
                path.display()
            );
        }
    }
    assert!(files > 10, "the sources were read");
    // No capability file (read by Tauri when none is named), no permission manifest of the app's own, no generated ACL schemas and no build
    // script (which is what writes them).
    for name in ["capabilities", "permissions", "gen", "build.rs"] {
        assert!(
            !crate_dir().join(name).exists(),
            "{name} exists in the crate"
        );
    }
    // The lockfile resolves no Tauri plugin: a plugin is what registers commands a page could call.
    let lock = std::fs::read_to_string(crate_dir().join("../../Cargo.lock")).unwrap();
    for line in lock.lines().filter(|l| l.starts_with("name = ")) {
        assert!(
            !line.starts_with("name = \"tauri-plugin-"),
            "the lockfile resolves {line}"
        );
    }
    // And the manifest names none.
    let deps = manifest()["dependencies"].clone();
    for d in deps.as_array().unwrap() {
        assert!(
            !d["name"].as_str().unwrap().starts_with("tauri-plugin"),
            "{}",
            d["name"]
        );
    }
}

// @spec DESK-WV-003, DESK-LAY-009
#[test]
fn the_content_security_policy_is_the_librarys_configured_policy() {
    let conf = config();
    let csp = conf["app"]["security"]["csp"]
        .as_str()
        .expect("the CSP is one string");
    assert_eq!(csp, configured_content_security_policy());
    for needle in [
        "default-src 'none'",
        "script-src 'self'",
        "style-src 'self'",
        "frame-src 'self'",
        "connect-src 'self'",
        "img-src 'self' data: blob:",
        "media-src 'self' data: blob:",
    ] {
        assert!(csp.contains(needle), "{needle} in {csp}");
    }
    for word in ["unsafe-inline", "unsafe-eval", "*"] {
        assert!(!csp.contains(word), "{word} in {csp}");
    }
}

// @spec DESK-WV-003
#[test]
fn the_configured_policy_is_the_policy_of_an_origin_with_the_origin_written_as_self() {
    let concrete = Policy::new("http://127.0.0.1:4100/")
        .unwrap()
        .content_security_policy();
    let configured = configured_content_security_policy();
    // A WebSocket to the origin is the origin's own `'self'` under CSP level 3, so the file has no `ws://` source.
    assert_eq!(
        concrete.replace(" ws://127.0.0.1:4100", ""),
        configured.replace("'self'", "http://127.0.0.1:4100")
    );
}

// @spec DESK-BLD-030
#[test]
fn the_appimage_bundles_the_media_framework_the_webview_plays_audio_through() {
    assert_eq!(
        config()["bundle"]["linux"]["appimage"]["bundleMediaFramework"],
        serde_json::json!(true),
        "the bundler gathers GStreamer's plugins and installs the launcher hook that points GStreamer at them alone"
    );
}

// @spec DESK-BLD-002, DESK-BLD-012
#[test]
fn the_one_bundle_is_an_appimage_that_carries_no_dashboard_ui_and_no_docs() {
    let conf = config();
    assert_eq!(conf["bundle"]["targets"], serde_json::json!(["appimage"]));
    assert!(
        conf["bundle"]["linux"]["appimage"].is_object(),
        "the AppImage bundle is configured, so the bundler gathers the webview's libraries"
    );
    let build = &conf["build"];
    for key in [
        "frontendDist",
        "devUrl",
        "beforeBuildCommand",
        "beforeDevCommand",
    ] {
        assert!(
            build.get(key).is_none(),
            "build.{key} would bundle or serve a UI"
        );
    }
    assert!(
        conf["bundle"]["resources"].is_null()
            || conf["bundle"]["resources"]
                .as_array()
                .is_some_and(Vec::is_empty),
        "no resource is bundled: the UI and the docs are read from the checkout"
    );
    assert!(
        conf["bundle"]["linux"]["appimage"]["files"]
            .as_object()
            .is_none_or(|f| f.is_empty()),
        "no file is copied into the AppImage"
    );
    assert_eq!(
        conf["app"]["windows"],
        serde_json::json!([]),
        "no window is declared: the library opens it"
    );
    for icon in conf["bundle"]["icon"].as_array().expect("icons") {
        let path = crate_dir().join(icon.as_str().unwrap());
        assert!(path.is_file(), "{}", path.display());
    }
    assert!(crate_dir().join("icons/icon.png").is_file());
}

/// The manifest as `cargo metadata --no-deps` reports it: it resolves nothing and builds nothing.
fn manifest() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
            "--manifest-path",
        ])
        .arg(crate_dir().join("Cargo.toml"))
        .output()
        .expect("cargo metadata");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let all: Value = serde_json::from_slice(&out.stdout).unwrap();
    all["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "cohost-desktop")
        .cloned()
        .expect("the package")
}

/// A crate of the windowing toolkit: Tauri and its plugins, the build helper and the GTK bindings.
fn is_toolkit(name: &str) -> bool {
    name == "tauri"
        || name.starts_with("tauri-")
        || name == "gtk"
        || name == "wry"
        || name == "tao"
        || name.starts_with("webkit2gtk")
}

// @spec DESK-LAY-002
#[test]
fn every_toolkit_dependency_is_optional_in_every_table_and_only_the_window_feature_names_it() {
    let package = manifest();
    let deps = package["dependencies"].as_array().unwrap();
    let toolkit: Vec<&Value> = deps
        .iter()
        .filter(|d| is_toolkit(d["name"].as_str().unwrap()))
        .collect();
    assert!(toolkit.len() >= 2, "the toolkit dependencies were found");
    for d in &toolkit {
        assert_eq!(
            d["optional"], true,
            "{} is optional (kind {})",
            d["name"], d["kind"]
        );
    }
    let features = package["features"].as_object().unwrap();
    let window: Vec<&str> = features["window"]
        .as_array()
        .expect("the feature `window`")
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    for d in &toolkit {
        let name = d["name"].as_str().unwrap();
        assert!(
            window.contains(&format!("dep:{name}").as_str()),
            "`window` enables {name}"
        );
        for (feature, members) in features.iter().filter(|(f, _)| *f != "window") {
            assert!(
                !members
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m.as_str().unwrap().contains(name)),
                "feature `{feature}` names {name}"
            );
        }
    }
    // Every optional dependency of the crate is a toolkit crate: nothing else hides behind the feature.
    for d in deps.iter().filter(|d| d["optional"] == true) {
        assert!(is_toolkit(d["name"].as_str().unwrap()), "{}", d["name"]);
    }
    // And no feature but `window` exists, nor a default one that turns it on.
    assert_eq!(features.keys().cloned().collect::<Vec<_>>(), ["window"]);
}

// @spec DESK-LAY-003, DESK-LAY-002
#[test]
fn the_default_build_resolves_no_toolkit_crate() {
    // `cargo tree` over the default features lists the crates the default build compiles; reading the lockfile alone cannot tell that.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "tree",
            "-p",
            "cohost-desktop",
            "-e",
            "normal,build,dev",
            "--prefix",
            "none",
            "--offline",
        ])
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")))
        .output()
        .expect("cargo tree");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8_lossy(&out.stdout);
    for line in tree.lines() {
        let name = line.split_whitespace().next().unwrap_or("");
        for banned in [
            "tauri",
            "wry",
            "tao",
            "gtk",
            "gdk",
            "glib",
            "gio",
            "cairo",
            "pango",
            "atk",
            "webkit2gtk",
            "soup3",
            "javascriptcore",
        ] {
            assert!(
                !(name == banned || name.starts_with(&format!("{banned}-"))),
                "the default build resolves {name}"
            );
        }
    }
}
