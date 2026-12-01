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
