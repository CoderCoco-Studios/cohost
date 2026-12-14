//! Helpers the control crate's integration tests share.
#![allow(dead_code)]
use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput};
use serde_json::{Map, Value};
use std::sync::{Arc, Mutex};

const BASE_YAML: &str = "cohost: { name: Coco, streamer: Chris }
llm: { model: m, embed_model: e }
vision: { model: v, obs: {} }
chat: { twitch: {} }
brain: {}
voice: {}
avatar: { vtube_studio: {}, vmc: {} }
ears: {}
dashboard: {}
";

fn key_of(line: &str) -> Option<&str> {
    let (k, _) = line.split_once(':')?;
    (!k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c == '_')).then_some(k)
}

/// A validated configuration: the minimal settings with each top-level section `extra` (YAML lines) gives replacing its own.
pub fn config(extra: &str) -> Value {
    let keys: Vec<&str> = extra.lines().filter_map(key_of).collect();
    let base: Vec<&str> = BASE_YAML
        .lines()
        .filter(|l| key_of(l).is_none_or(|k| !keys.contains(&k)))
        .collect();
    let text = format!("{}\n{extra}", base.join("\n"));
    let r = cohost_config::pipeline::parse_config_text(&text, &Map::new(), &Vec::new());
    assert_eq!(r["ok"], true, "{}", r["issues"]);
    r["config"].clone()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub file: String,
    pub args: Vec<String>,
    pub timeout_ms: Option<u64>,
}

/// A fake exec: `docker info` answers `runtimes`, `nvidia-smi` succeeds when `nvidia_smi`, anything else succeeds with no output.
#[derive(Clone)]
pub struct FakeExec {
    pub calls: Arc<Mutex<Vec<Call>>>,
    pub runtimes: Arc<Mutex<String>>,
    pub nvidia_smi: bool,
    /// Per executable, the answer to `info` when it differs from `runtimes`.
    pub per_bin: Arc<Mutex<Vec<(String, String)>>>,
}

impl FakeExec {
    pub fn new(runtimes: &str, nvidia_smi: bool) -> Self {
        Self {
            calls: Default::default(),
            runtimes: Arc::new(Mutex::new(runtimes.to_string())),
            nvidia_smi,
            per_bin: Default::default(),
        }
    }
    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

impl Exec for FakeExec {
    async fn exec(
        &self,
        file: &str,
        args: &[String],
        opts: &ExecOptions,
    ) -> Result<ExecOutput, ExecError> {
        self.calls.lock().unwrap().push(Call {
            file: file.to_string(),
            args: args.to_vec(),
            timeout_ms: opts.timeout_ms,
        });
        if args.first().map(String::as_str) == Some("info") {
            let own = self
                .per_bin
                .lock()
                .unwrap()
                .iter()
                .find(|(b, _)| b == file)
                .map(|(_, r)| r.clone());
            return Ok(ExecOutput {
                stdout: own.unwrap_or_else(|| self.runtimes.lock().unwrap().clone()),
                stderr: String::new(),
            });
        }
        if file.starts_with("nvidia-smi") {
            return if self.nvidia_smi {
                Ok(ExecOutput::default())
            } else {
                Err(ExecError::new("no gpu"))
            };
        }
        Ok(ExecOutput::default())
    }
}

/// One recorded run of a scripted exec.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub file: String,
    pub args: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    pub cwd: std::path::PathBuf,
    pub timeout_ms: Option<u64>,
}

type Script = dyn Fn(&str, &[String]) -> Result<ExecOutput, ExecError> + Send + Sync;

/// An exec that answers each run through a closure and records it.
#[derive(Clone)]
pub struct ScriptExec {
    pub runs: Arc<Mutex<Vec<Run>>>,
    script: Arc<Script>,
}

impl ScriptExec {
    pub fn new(
        script: impl Fn(&str, &[String]) -> Result<ExecOutput, ExecError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            runs: Default::default(),
            script: Arc::new(script),
        }
    }
    pub fn runs(&self) -> Vec<Run> {
        self.runs.lock().unwrap().clone()
    }
}

impl Exec for ScriptExec {
    async fn exec(
        &self,
        file: &str,
        args: &[String],
        opts: &ExecOptions,
    ) -> Result<ExecOutput, ExecError> {
        self.runs.lock().unwrap().push(Run {
            file: file.into(),
            args: args.to_vec(),
            env: opts.env.clone(),
            cwd: opts.cwd.clone(),
            timeout_ms: opts.timeout_ms,
        });
        (self.script)(file, args)
    }
}

pub fn out(stdout: &str) -> Result<ExecOutput, ExecError> {
    Ok(ExecOutput {
        stdout: stdout.into(),
        stderr: String::new(),
    })
}

/// A failed run whose stderr is `stderr` (a program that exited 1).
pub fn fail(stderr: &str) -> Result<ExecOutput, ExecError> {
    Err(ExecError {
        message: "exit 1".into(),
        stdout: String::new(),
        stderr: stderr.into(),
        code: Some(1),
        signal: None,
        killed: false,
    })
}

/// An observe-scope read of the `stack` defaults with the GPU overlay off, so no test runs a GPU detection.
#[derive(Clone)]
pub struct NoGpu;

impl cohost_control::compose::StackReader for NoGpu {
    async fn read(&self) -> Result<Option<cohost_control::compose::StackSettings>, String> {
        Ok(Some(cohost_control::compose::StackSettings {
            gpu: cohost_control::compose::Gpu::Off,
            ..cohost_control::compose::STACK_DEFAULTS
        }))
    }
}

/// The prefix every Compose command starts with (no GPU overlay).
pub fn base() -> Vec<String> {
    ["compose", "-f", "docker-compose.yml"]
        .map(String::from)
        .to_vec()
}

/// The prefix of an observe-scope command: every profile (CTRL-STACK-032).
pub fn observe() -> Vec<String> {
    let mut v = base();
    for p in cohost_control::compose::COMPOSE_PROFILES {
        v.extend(["--profile".to_string(), p.to_string()]);
    }
    v
}

/// The shipped files of an installed layout under `dir` (`compose/` and `docker/`), each a short stub, so the builder can write its
/// runtime copy (CTRL-STACK-062). Written once; a second call keeps them.
#[allow(dead_code)]
pub fn shipped(dir: &std::path::Path) -> cohost_control::compose::ComposeFiles {
    let dir = &dir.join("app");
    for (rel, text) in [
        ("compose/docker-compose.yml", "name: cohost\nservices: {}\n"),
        ("compose/docker-compose.gpu.yml", "services: {}\n"),
        (
            "docker/tts-pocket/entrypoint.sh",
            "#!/bin/sh\nexec \"$@\"\n",
        ),
        ("docker/stt-nemotron/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/stt.toml", "[x]\n"),
    ] {
        let path = dir.join(rel);
        if !path.exists() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
    }
    cohost_control::compose::ComposeFiles::installed(dir)
}

/// The runtime copy the builder writes for `data` at the test version: `runtime/0.0.0-test` (CTRL-STACK-062).
#[allow(dead_code)]
pub fn runtime_of(data: &std::path::Path) -> std::path::PathBuf {
    data.join("runtime").join("0.0.0-test")
}

/// A checkout at `dir` holding stub Compose files, the development overlay and the container files, so the builder can write its
/// runtime copy in the checkout layout (CTRL-STACK-062, CTRL-STACK-064). Written once; a second call keeps them.
#[allow(dead_code)]
pub fn checkout(dir: &std::path::Path) -> cohost_control::compose::ComposeFiles {
    for (rel, text) in [
        ("docker-compose.yml", "name: cohost\nservices: {}\n"),
        ("docker-compose.gpu.yml", "services: {}\n"),
        ("docker-compose.build.yml", "services: {}\n"),
        ("docker/tts-pocket/entrypoint.sh", "#!/bin/sh\n"),
        ("docker/stt-nemotron/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/stt.toml", "[x]\n"),
    ] {
        let path = dir.join(rel);
        if !path.exists() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
    }
    cohost_control::compose::ComposeFiles::checkout(dir)
}

/// The prefix of a checkout's Compose command: the base file and the development overlay (CTRL-STACK-064), no GPU overlay.
#[allow(dead_code)]
pub fn checkout_base() -> Vec<String> {
    [
        "compose",
        "-f",
        "docker-compose.yml",
        "-f",
        "docker-compose.build.yml",
    ]
    .map(String::from)
    .to_vec()
}

/// The prefix of a checkout's observe-scope command: every profile (CTRL-STACK-032).
#[allow(dead_code)]
pub fn checkout_observe() -> Vec<String> {
    let mut v = checkout_base();
    for p in cohost_control::compose::COMPOSE_PROFILES {
        v.extend(["--profile".to_string(), p.to_string()]);
    }
    v
}
