//! The runtime copy of the Compose files (CTRL-STACK-062), the development overlay of the checkout layout (CTRL-STACK-064) and the
//! project every command addresses from any copy (CTRL-STACK-053).
mod common;
use cohost_control::compose::{
    ComposeBuilder, ComposeBuilderOptions, ComposeFiles, DockerSetting, Gpu, STACK_DEFAULTS,
    StackReader, StackSettings,
};
use common::FakeExec;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone)]
struct Settings(StackSettings);
impl StackReader for Settings {
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        Ok(Some(self.0.clone()))
    }
}

fn off() -> StackSettings {
    StackSettings {
        gpu: Gpu::Off,
        ..STACK_DEFAULTS
    }
}

/// A checkout at `root` holding the files a copy takes, each a stub.
fn checkout(root: &Path) -> ComposeFiles {
    for (rel, text) in [
        ("docker-compose.yml", "name: cohost\nservices: {}\n"),
        ("docker-compose.gpu.yml", "services: {}\n"),
        ("docker-compose.build.yml", "services: {}\n"),
        ("docker/tts-pocket/entrypoint.sh", "#!/bin/sh\n"),
        ("docker/stt-nemotron/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/stt.toml", "[x]\n"),
    ] {
        std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
        std::fs::write(root.join(rel), text).unwrap();
    }
    ComposeFiles::checkout(root)
}

fn builder(
    exec: &FakeExec,
    data: &Path,
    files: ComposeFiles,
    settings: StackSettings,
    env: &[(&str, &str)],
) -> ComposeBuilder<FakeExec, Settings> {
    ComposeBuilder::new(ComposeBuilderOptions {
        exec: exec.clone(),
        data_dir: data.to_path_buf(),
        version: "1.2.3".into(),
        files,
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        on_path: Some(Box::new(|n, _| n == "docker" || n == "docker.exe")),
        observe: Settings(settings),
        gpu: None,
    })
}

fn exec() -> FakeExec {
    FakeExec::new("{\"runc\":{}}", false)
}

/// Every file under `dir`, by its path relative to `dir`, sorted.
fn tree(dir: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for e in std::fs::read_dir(dir.join(&rel)).unwrap() {
            let e = e.unwrap();
            let r = rel.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                stack.push(r);
            } else {
                out.push(r.display().to_string());
            }
        }
    }
    out.sort();
    out
}

// @spec CTRL-STACK-062, DSRV-LOC-026
#[tokio::test]
async fn the_installed_copy_is_written_under_the_data_folder_at_the_apps_version_and_the_command_runs_in_it()
 {
    let t = tempfile::tempdir().unwrap();
    let files = common::shipped(&t.path().join("res"));
    let res = t.path().join("res").join("app");
    std::fs::set_permissions(
        res.join("docker/tts-pocket/entrypoint.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let data = t.path().join("data");
    let b = builder(&exec(), &data, files, off(), &[]);
    let copy = data.join("runtime").join("1.2.3");
    assert_eq!(b.runtime_dir(), copy.as_path());
    b.observe(&["ps"]).await.unwrap();
    assert_eq!(
        tree(&copy),
        [
            "docker-compose.gpu.yml",
            "docker-compose.yml",
            "docker/stt-kyutai/Dockerfile",
            "docker/stt-kyutai/stt.toml",
            "docker/stt-nemotron/Dockerfile",
            "docker/tts-pocket/entrypoint.sh",
        ]
    );
    assert_eq!(
        std::fs::read(copy.join("docker-compose.yml")).unwrap(),
        std::fs::read(res.join("compose/docker-compose.yml")).unwrap()
    );
    let mode = std::fs::metadata(copy.join("docker/tts-pocket/entrypoint.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111, "the entry point stays executable");
    // Nothing is written to the resources.
    assert_eq!(tree(&res).len(), 6);
}

// @spec CTRL-STACK-062
#[tokio::test]
async fn a_file_is_rewritten_only_when_its_bytes_differ_and_a_stray_container_file_is_removed() {
    let t = tempfile::tempdir().unwrap();
    let files = common::shipped(t.path());
    let res = t.path().join("app");
    let data = t.path().join("data");
    let b = builder(&exec(), &data, files, off(), &[]);
    b.observe(&["ps"]).await.unwrap();
    let copy = b.runtime_dir().to_path_buf();
    let gpu = copy.join("docker-compose.gpu.yml");
    let ino = |p: &Path| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap());
    let before = ino(&gpu);

    std::fs::write(
        res.join("compose/docker-compose.yml"),
        "name: cohost\nservices: {a: {}}\n",
    )
    .unwrap();
    std::fs::write(copy.join("docker/stt-nemotron/stale.py"), "x").unwrap();
    std::fs::write(copy.join("notes.txt"), "kept").unwrap();
    b.observe(&["ps"]).await.unwrap();

    assert_eq!(ino(&gpu), before, "an unchanged file is not rewritten");
    assert_eq!(
        std::fs::read_to_string(copy.join("docker-compose.yml")).unwrap(),
        "name: cohost\nservices: {a: {}}\n"
    );
    assert!(!copy.join("docker/stt-nemotron/stale.py").exists());
    assert!(
        copy.join("notes.txt").exists(),
        "only the copy's docker/ is pruned"
    );
    assert!(
        tree(&copy).iter().all(|p| !p.ends_with(".tmp")),
        "no temporary file is left: {:?}",
        tree(&copy)
    );
}

// @spec CTRL-STACK-062
#[tokio::test]
async fn a_resource_that_cannot_be_read_runs_no_command_and_the_detail_names_it() {
    let t = tempfile::tempdir().unwrap();
    let files = common::shipped(t.path());
    std::fs::remove_dir_all(t.path().join("app/docker/stt-kyutai")).unwrap();
    let e = exec();
    let b = builder(&e, &t.path().join("data"), files, off(), &[]);
    let err = b.observe(&["ps"]).await.unwrap_err();
    assert!(
        err.starts_with("the Compose files cannot be copied to the data folder: ")
            && err.contains(&t.path().join("app/docker/stt-kyutai").display().to_string()),
        "{err}"
    );
    assert!(e.calls().is_empty(), "nothing ran");
}

// @spec CTRL-STACK-064, CTRL-STACK-031, CTRL-STACK-001, DSRV-LOC-026
#[tokio::test]
async fn a_checkout_adds_the_development_overlay_last_and_names_its_root_as_the_source() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("ws");
    let data = t.path().join("data");
    let b = builder(
        &exec(),
        &data,
        checkout(&root),
        StackSettings {
            gpu: Gpu::On,
            ..off()
        },
        &[("COHOST_SOURCE_DIR", "/elsewhere")],
    );
    assert_eq!(
        b.runtime_dir(),
        data.join("runtime").join("checkout").as_path()
    );
    let c = b.observe(&["ps"]).await.unwrap();
    assert_eq!(
        c.args[..7],
        [
            "compose",
            "-f",
            "docker-compose.yml",
            "-f",
            "docker-compose.gpu.yml",
            "-f",
            "docker-compose.build.yml"
        ]
    );
    assert_eq!(c.env["COHOST_SOURCE_DIR"], root.display().to_string());
    assert!(b.runtime_dir().join("docker-compose.build.yml").is_file());
    // Nothing is written in the checkout.
    assert_eq!(tree(&root).len(), 7);
}

// @spec CTRL-STACK-064, CTRL-STACK-001
#[tokio::test]
async fn the_installed_layout_passes_no_overlay_and_removes_an_inherited_source_folder() {
    let t = tempfile::tempdir().unwrap();
    let b = builder(
        &exec(),
        &t.path().join("data"),
        common::shipped(t.path()),
        off(),
        &[("COHOST_SOURCE_DIR", "/elsewhere"), ("BASE", "1")],
    );
    let c = b.observe(&["ps"]).await.unwrap();
    assert!(!c.args.iter().any(|a| a == "docker-compose.build.yml"));
    assert!(!c.env.contains_key("COHOST_SOURCE_DIR"));
    assert_eq!(c.env["BASE"], "1");
    assert!(!b.runtime_dir().join("docker-compose.build.yml").exists());
}

// @spec CTRL-RUNTIME-012
#[tokio::test]
async fn for_docker_exe_a_checkout_also_forwards_the_source_folder_as_a_path() {
    let exe = StackSettings {
        docker_bin: DockerSetting::DockerExe,
        ..off()
    };
    let t = tempfile::tempdir().unwrap();
    let c = builder(
        &exec(),
        &t.path().join("data"),
        checkout(&t.path().join("ws")),
        exe.clone(),
        &[],
    )
    .observe(&["ps"])
    .await
    .unwrap();
    assert_eq!(
        c.env["WSLENV"],
        "COHOST_ISOLATION:KOKORO_IMAGE:SPEACHES_IMAGE:COHOST_DATA_DIR/p:COHOST_VERSION:COHOST_SOURCE_DIR/p"
    );
    let installed = builder(
        &exec(),
        &t.path().join("data2"),
        common::shipped(t.path()),
        exe,
        &[],
    )
    .observe(&["ps"])
    .await
    .unwrap();
    assert_eq!(
        installed.env["WSLENV"],
        "COHOST_ISOLATION:KOKORO_IMAGE:SPEACHES_IMAGE:COHOST_DATA_DIR/p:COHOST_VERSION"
    );
}

// @spec CTRL-STACK-053
#[tokio::test]
async fn every_copy_addresses_the_one_project_with_no_project_flag() {
    let t = tempfile::tempdir().unwrap();
    let a = builder(
        &exec(),
        &t.path().join("one"),
        checkout(&t.path().join("worktree-b")),
        off(),
        &[("COMPOSE_PROJECT_NAME", "other")],
    );
    let b = builder(
        &exec(),
        &t.path().join("two"),
        common::shipped(t.path()),
        off(),
        &[],
    );
    for c in [
        a.observe(&["ps"]).await.unwrap(),
        b.observe(&["ps"]).await.unwrap(),
    ] {
        assert!(
            !c.args.iter().any(|x| x == "-p"
                || x.starts_with("--project-name")
                || x.starts_with("--project-directory")),
            "{:?}",
            c.args
        );
        assert!(!c.env.contains_key("COMPOSE_PROJECT_NAME"));
    }
    for dir in [a.runtime_dir(), b.runtime_dir()] {
        let text = std::fs::read_to_string(dir.join("docker-compose.yml")).unwrap();
        assert!(text.starts_with("name: cohost\n"));
    }
}

// @spec CTRL-STACK-062
#[test]
fn the_copy_of_the_repository_holds_every_container_file_the_compose_file_mounts_or_builds_from() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let t = tempfile::tempdir().unwrap();
    cohost_control::runtime_copy::write_runtime_copy(&ComposeFiles::checkout(&repo), t.path())
        .unwrap();
    let text = std::fs::read_to_string(repo.join("docker-compose.yml")).unwrap();
    let doc = cohost_config::yaml::parse_yaml(&text).unwrap();
    let mut named = vec![];
    for (_, svc) in doc["services"].as_object().unwrap() {
        if let Some(ctx) = svc["build"]["context"].as_str()
            && !ctx.contains("://")
        {
            named.push(ctx.trim_start_matches("./").to_string());
        }
        for v in svc["volumes"].as_array().into_iter().flatten() {
            let source = v
                .as_str()
                .map(|s| s.split(':').next().unwrap().to_string())
                .or_else(|| v["source"].as_str().map(String::from));
            if let Some(s) = source.filter(|s| s.starts_with("./") || s.starts_with("docker/")) {
                named.push(s.trim_start_matches("./").to_string());
            }
        }
    }
    assert!(named.len() >= 3, "{named:?}");
    for rel in named {
        let (src, copy) = (repo.join(&rel), t.path().join(&rel));
        if src.is_dir() {
            assert_eq!(
                tree(&src),
                tree(&copy),
                "{rel}: every file of the folder is copied"
            );
        } else {
            assert_eq!(
                std::fs::read(&src).unwrap(),
                std::fs::read(&copy).unwrap(),
                "{rel}"
            );
        }
    }
}

// @spec CTRL-STACK-062
#[tokio::test]
async fn a_copy_file_that_cannot_be_written_runs_no_command_and_the_detail_names_it() {
    let t = tempfile::tempdir().unwrap();
    let e = exec();
    let b = builder(
        &e,
        &t.path().join("data"),
        common::shipped(t.path()),
        off(),
        &[],
    );
    // A folder where the Compose file belongs: the rename over it fails, whoever runs the test.
    let target = b.runtime_dir().join("docker-compose.yml");
    std::fs::create_dir_all(target.join("x")).unwrap();
    let err = b.observe(&["ps"]).await.unwrap_err();
    assert!(
        err.contains(&format!("{} cannot be written", target.display())),
        "{err}"
    );
    assert!(e.calls().is_empty(), "nothing ran");
}

// @spec CTRL-STACK-062
#[tokio::test]
async fn a_stray_that_cannot_be_removed_runs_no_command_and_the_detail_names_it() {
    let t = tempfile::tempdir().unwrap();
    let probe = t.path().join("probe");
    std::fs::write(&probe, "").unwrap();
    if std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&probe).unwrap()) == 0 {
        eprintln!("skipped: root removes any file");
        return;
    }
    let e = exec();
    let b = builder(
        &e,
        &t.path().join("data"),
        common::shipped(t.path()),
        off(),
        &[],
    );
    b.observe(&["ps"]).await.unwrap();
    let dir = b.runtime_dir().join("docker/stt-nemotron");
    std::fs::write(dir.join("stale.py"), "x").unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let err = b.observe(&["ps"]).await.unwrap_err();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        err.contains(&format!(
            "{} cannot be removed",
            dir.join("stale.py").display()
        )),
        "{err}"
    );
}

// @spec CTRL-STACK-062
#[tokio::test]
async fn a_mode_change_is_copied_a_linked_folder_is_followed_and_stale_temporaries_and_empty_folders_go()
 {
    let t = tempfile::tempdir().unwrap();
    let files = common::shipped(t.path());
    let res = t.path().join("app");
    // A folder of the engine's sources that is a symbolic link is copied as a folder.
    let shared = t.path().join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("model.toml"), "m").unwrap();
    std::os::unix::fs::symlink(&shared, res.join("docker/stt-kyutai/configs")).unwrap();
    let b = builder(&exec(), &t.path().join("data"), files, off(), &[]);
    b.observe(&["ps"]).await.unwrap();
    let copy = b.runtime_dir().to_path_buf();
    assert_eq!(
        std::fs::read_to_string(copy.join("docker/stt-kyutai/configs/model.toml")).unwrap(),
        "m"
    );

    let entry = res.join("docker/tts-pocket/entrypoint.sh");
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
    let stale = copy.join("docker/stt-nemotron/.Dockerfile.1.0.tmp");
    let live = copy.join("docker/stt-nemotron/.Dockerfile.2.0.tmp");
    for p in [&stale, &live] {
        std::fs::write(p, "part").unwrap();
    }
    std::fs::File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    std::fs::create_dir_all(copy.join("docker/retired/sub")).unwrap();
    std::fs::write(copy.join("docker/retired/sub/old"), "x").unwrap();
    b.observe(&["ps"]).await.unwrap();

    let mode = std::fs::metadata(copy.join("docker/tts-pocket/entrypoint.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o777,
        0o755,
        "the new mode reaches the copy though the bytes are the same"
    );
    assert!(
        !stale.exists(),
        "a temporary file left by an ended process is removed"
    );
    assert!(
        live.exists(),
        "a recent temporary file may be another command's write"
    );
    assert!(
        !copy.join("docker/retired").exists(),
        "an emptied folder is removed"
    );
}

// @spec CTRL-STACK-062
#[tokio::test]
async fn a_read_only_resource_gives_a_copy_its_owner_can_rewrite() {
    let t = tempfile::tempdir().unwrap();
    let files = common::shipped(t.path());
    let gpu = t.path().join("app/compose/docker-compose.gpu.yml");
    std::fs::set_permissions(&gpu, std::fs::Permissions::from_mode(0o444)).unwrap();
    let b = builder(&exec(), &t.path().join("data"), files, off(), &[]);
    b.observe(&["ps"]).await.unwrap();
    let mode = std::fs::metadata(b.runtime_dir().join("docker-compose.gpu.yml"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o644);
}
