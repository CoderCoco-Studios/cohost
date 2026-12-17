//! The optional services and the one Compose argv builder (CTRL-STACK-025 to CTRL-STACK-037).
//!
//! Seven Compose services are optional, each in its own profile. Whether one runs is derived from the settings that turn its feature
//! on and from what that feature needs, from one read of the settings store. Every `docker compose` command the control plane runs
//! is built here: the executable, `compose -f docker-compose.yml`, the GPU overlay when it applies, the profile flags of the command's
//! scope, then the command's own arguments, with an environment that carries `COHOST_ISOLATION` and the engine images and no
//! `COMPOSE_*` variable. It passes no `-p`: the project is the `name: cohost` the Compose file declares (CTRL-STACK-053).

use crate::docker::{DockerBin, on_path_default, resolve_docker_bin};
use crate::exec::{Exec, ExecOptions};
pub use crate::runtime_copy::ComposeFiles;
use crate::runtime_copy::{BUILD_OVERLAY, write_runtime_copy};
use crate::util::{js_trim, slice_utf16};
use cohost_config::pipeline::{Overrides, encode_isolation};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

// ---- the derivation

pub struct OptionalService {
    pub service: &'static str,
    pub profile: &'static str,
}

/// The optional services in manifest order, each with its Compose profile.
pub const OPTIONAL_SERVICES: [OptionalService; 7] = [
    OptionalService {
        service: "eyes",
        profile: "eyes",
    },
    OptionalService {
        service: "ears",
        profile: "ears",
    },
    OptionalService {
        service: "mouth",
        profile: "mouth",
    },
    OptionalService {
        service: "connector-discord",
        profile: "discord",
    },
    OptionalService {
        service: "tts-pocket",
        profile: "pocket",
    },
    OptionalService {
        service: "stt-nemotron",
        profile: "nemotron",
    },
    OptionalService {
        service: "stt-kyutai",
        profile: "kyutai",
    },
];

/// Every profile the Compose file defines: the optional services' and `maintenance` (the one-shots `consolidate`, `reembed`, `reflect`).
pub const COMPOSE_PROFILES: [&str; 8] = [
    "eyes",
    "ears",
    "mouth",
    "discord",
    "pocket",
    "nemotron",
    "kyutai",
    "maintenance",
];

/// The profile of a Compose service that has one.
fn profile_of(service: &str) -> Option<&'static str> {
    match service {
        "consolidate" | "reembed" | "reflect" => Some("maintenance"),
        _ => OPTIONAL_SERVICES
            .iter()
            .find(|s| s.service == service)
            .map(|s| s.profile),
    }
}

/// What the derivation reads: the validated settings tree and the secret paths holding a credential (the store's one read of both,
/// settings-store STORE-SET-008).
pub use cohost_store::store::StackRead;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceDerivation {
    pub service: &'static str,
    pub on: bool,
    /// Why it is off.
    pub reason: Option<String>,
}

/// True when `url` is an `http` URL whose host is `host` (compared case-insensitively) and whose port (80 when absent) is `port`,
/// whatever its path.
pub fn addresses_compose_service(url: &str, host: &str, port: u16) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    u.scheme() == "http"
        && u.host_str().is_some_and(|h| h.eq_ignore_ascii_case(host))
        && u.port_or_known_default() == Some(port)
}

fn url_reason(key: &str, url: &str, host: &str, port: u16) -> Option<String> {
    if js_trim(url).is_empty() {
        return Some(format!("{key} is blank"));
    }
    if addresses_compose_service(url, host, port) {
        return None;
    }
    Some(format!(
        "{key} does not address the Compose service {host}:{port}: the engine runs outside Compose"
    ))
}

fn str_at<'a>(c: &'a Value, path: &[&str]) -> &'a str {
    path.iter().fold(c, |v, k| &v[*k]).as_str().unwrap_or("")
}

fn bool_at(c: &Value, path: &[&str]) -> bool {
    path.iter()
        .fold(c, |v, k| &v[*k])
        .as_bool()
        .unwrap_or(false)
}

/// The optional services, in manifest order, derived from one read: each on or off, with the reason naming the setting or
/// credential that keeps it off. Pure: it reads nothing but `read`.
// @spec CTRL-STACK-025, CTRL-STACK-026, CTRL-STACK-027, CTRL-STACK-028, CTRL-STACK-029, CTRL-STACK-030
pub fn derive_optional_services(read: &StackRead) -> Vec<ServiceDerivation> {
    let c = &read.config;

    // CTRL-STACK-026: the first failing condition, in order.
    let discord = |k: &str| str_at(c, &["connections", "discord", k]);
    let discord_reason: Option<String> = if !bool_at(c, &["connections", "discord", "enabled"]) {
        Some("connections.discord.enabled is false".into())
    } else if !read
        .credentials
        .iter()
        .any(|p| p == "connections.discord.token")
    {
        Some("connections.discord.token is not set".into())
    } else if discord("guild_id").is_empty() {
        Some("connections.discord.guild_id is empty".into())
    } else if discord("voice_channel_id").is_empty() {
        Some("connections.discord.voice_channel_id is empty".into())
    } else {
        None
    };

    // CTRL-STACK-027: one effective source with its need met.
    let mut sources: Vec<String> = Vec::new();
    match c["ears"]["sources"].as_array() {
        Some(list) => {
            for s in list.iter().filter_map(Value::as_str) {
                if !sources.iter().any(|x| x == s) {
                    sources.push(s.to_string());
                }
            }
        }
        None => sources.push("discord".into()),
    }
    let source_need = |s: &str| -> Option<String> {
        match s {
            "dir" if str_at(c, &["ears", "dir", "path"]).is_empty() => {
                Some("ears.dir.path is empty".into())
            }
            "discord" => discord_reason.clone(),
            _ => None, // http, and a connector outside Compose (such as the desktop capture helper), need nothing
        }
    };
    let ears_unmet: Vec<(String, Option<String>)> = sources
        .iter()
        .map(|s| (s.clone(), source_need(s)))
        .collect();
    let ears_reason: Option<String> = if sources.is_empty() {
        Some("ears.sources is empty".into())
    } else if ears_unmet.iter().any(|(_, r)| r.is_none()) {
        None
    } else {
        Some(
            ears_unmet
                .iter()
                .map(|(s, r)| format!("{s}: {}", r.as_deref().unwrap_or("")))
                .collect::<Vec<_>>()
                .join("; "),
        )
    };

    // CTRL-STACK-028: one enabled output with its need met.
    let out = |name: &str| bool_at(c, &["mouth", "outputs", name, "enabled"]);
    let outputs: [(&str, bool, Option<String>); 4] = [
        ("discord", out("discord"), discord_reason.clone()),
        ("dryrun", out("dryrun"), None),
        ("file", out("file"), None),
        (
            "http",
            out("http"),
            str_at(c, &["mouth", "outputs", "http", "url"])
                .is_empty()
                .then(|| "mouth.outputs.http.url is empty".to_string()),
        ),
    ];
    let enabled: Vec<_> = outputs.iter().filter(|(_, e, _)| *e).collect();
    let mouth_reason: Option<String> = if enabled.is_empty() {
        Some("no mouth output is enabled".into())
    } else if enabled.iter().any(|(_, _, r)| r.is_none()) {
        None
    } else {
        Some(
            enabled
                .iter()
                .map(|(n, _, r)| format!("{n}: {}", r.as_deref().unwrap_or("")))
                .collect::<Vec<_>>()
                .join("; "),
        )
    };

    // CTRL-STACK-030: the engine chosen and its URL addressing the Compose service.
    let engine = str_at(c, &["voice", "engine"]);
    let pocket_reason = if engine != "pocket" {
        Some(format!("voice.engine is {engine}, not pocket"))
    } else {
        url_reason(
            "voice.pocket.url",
            str_at(c, &["voice", "pocket", "url"]),
            "tts-pocket",
            8000,
        )
    };
    let stt_engine = str_at(c, &["ears", "stt_engine"]);
    let stt_reason = |name: &str| -> Option<String> {
        if stt_engine != name {
            return Some(format!("ears.stt_engine is {stt_engine}, not {name}"));
        }
        if let Some(r) = &ears_reason {
            return Some(format!("ears.stt_engine is {name}, but ears is off ({r})"));
        }
        url_reason(
            &format!("ears.{name}.url"),
            str_at(c, &["ears", name, "url"]),
            &format!("stt-{name}"),
            8080,
        )
    };

    let item = |service: &'static str, reason: Option<String>| ServiceDerivation {
        service,
        on: reason.is_none(),
        reason,
    };
    vec![
        item(
            "eyes",
            (!bool_at(c, &["vision", "enabled"])).then(|| "vision.enabled is false".to_string()),
        ), // CTRL-STACK-029
        item("ears", ears_reason.clone()),
        item("mouth", mouth_reason),
        item("connector-discord", discord_reason),
        item("tts-pocket", pocket_reason),
        item("stt-nemotron", stt_reason("nemotron")),
        item("stt-kyutai", stt_reason("kyutai")),
    ]
}

// ---- the stack settings

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gpu {
    Auto,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerSetting {
    Auto,
    Docker,
    DockerExe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackImages {
    pub kokoro: String,
    pub speaches: String,
}

/// The `stack` section with every default filled in (config CFG-SCH-115 to CFG-SCH-117).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackSettings {
    pub gpu: Gpu,
    pub images: StackImages,
    pub docker_bin: DockerSetting,
}

/// The default of every `stack` key: what an observe-scope command uses while the store cannot be used (CTRL-STACK-035).
pub const STACK_DEFAULTS: StackSettings = StackSettings {
    gpu: Gpu::Auto,
    images: StackImages {
        kokoro: String::new(),
        speaches: String::new(),
    },
    docker_bin: DockerSetting::Auto,
};

/// The `stack` section of a validated settings tree, with its defaults.
pub fn stack_settings(config: &Value) -> StackSettings {
    let s = &config["stack"];
    if !s.is_object() {
        return STACK_DEFAULTS;
    }
    StackSettings {
        gpu: match s["gpu"].as_str() {
            Some("on") => Gpu::On,
            Some("off") => Gpu::Off,
            _ => Gpu::Auto,
        },
        images: StackImages {
            kokoro: s["images"]["kokoro"].as_str().unwrap_or("").to_string(),
            speaches: s["images"]["speaches"].as_str().unwrap_or("").to_string(),
        },
        docker_bin: match s["docker_bin"].as_str() {
            Some("docker") => DockerSetting::Docker,
            Some("docker.exe") => DockerSetting::DockerExe,
            _ => DockerSetting::Auto,
        },
    }
}

/// What a start-scope command is built from: the stack settings and the derivation of the same store read.
#[derive(Debug, Clone)]
pub struct StartPlan {
    pub stack: StackSettings,
    pub derivation: Vec<ServiceDerivation>,
}

pub fn start_plan(read: &StackRead) -> StartPlan {
    StartPlan {
        stack: stack_settings(&read.config),
        derivation: derive_optional_services(read),
    }
}

/// The observe-scope read of the `stack` section (CTRL-STACK-035): `Ok(None)` when the store cannot be used, so the defaults apply;
/// `Err` when it fails otherwise (a store that stays busy), which fails the command and never takes a default.
pub trait StackReader {
    fn read(&self) -> impl Future<Output = Result<Option<StackSettings>, String>> + Send;
}

// ---- the GPU detection

/// The process's last GPU detection per Docker executable (CTRL-STACK-033).
#[derive(Debug, Clone, Default)]
pub struct GpuState(Arc<Mutex<HashMap<String, bool>>>);

impl GpuState {
    pub fn get(&self, bin: &str) -> Option<bool> {
        self.0.lock().unwrap().get(bin).copied()
    }
    pub fn set(&self, bin: &str, found: bool) {
        self.0.lock().unwrap().insert(bin.to_string(), found);
    }
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

/// The detection every builder shares unless it is given its own state, as the process's one detection is shared (CTRL-STACK-033).
fn process_gpu() -> GpuState {
    static GPU: std::sync::OnceLock<GpuState> = std::sync::OnceLock::new();
    GPU.get_or_init(GpuState::default).clone()
}

const GPU_TIMEOUT_MS: u64 = 10_000;

fn is_exe(bin: &str) -> bool {
    let b = bin.as_bytes();
    b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".exe")
}

/// Whether a GPU is found: `info --format '{{json .Runtimes}}'` through `bin` names a runtime `nvidia`, or, for `docker.exe` only
/// (Docker Desktop on WSL2 can serve GPUs without registering that runtime), `nvidia-smi` or `nvidia-smi.exe` exits 0. A command
/// that fails, times out or does not parse finds none.
// @spec CTRL-STACK-033
pub async fn detect_gpu<E: Exec>(
    exec: &E,
    bin: &str,
    env: &BTreeMap<String, String>,
    cwd: &std::path::Path,
    on_path: &(dyn Fn(&str, &BTreeMap<String, String>) -> bool + Send + Sync),
) -> bool {
    let opts = ExecOptions {
        env: env.clone(),
        cwd: cwd.to_path_buf(),
        timeout_ms: Some(GPU_TIMEOUT_MS),
        ..Default::default()
    };
    let info = ["info", "--format", "{{json .Runtimes}}"].map(String::from);
    if let Ok(out) = exec.exec(bin, &info, &opts).await
        && let Ok(Value::Object(m)) = serde_json::from_str::<Value>(out.stdout.trim())
        && m.contains_key("nvidia")
    {
        return true;
    }
    if !is_exe(bin) {
        return false;
    }
    for smi in ["nvidia-smi", "nvidia-smi.exe"] {
        if on_path(smi, env) && exec.exec(smi, &[], &opts).await.is_ok() {
            return true;
        }
    }
    false
}

// ---- the builder

/// A Compose command ready to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeCommand {
    pub bin: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// A Docker command that is not a Compose command, with the same executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerCommand {
    pub bin: String,
    pub env: BTreeMap<String, String>,
}

type OnPath = Box<dyn Fn(&str, &BTreeMap<String, String>) -> bool + Send + Sync>;

pub struct ComposeBuilderOptions<E, S> {
    pub exec: E,
    /// Where the shipped Compose and container files are, by layout (dashboard-server DSRV-LOC-024).
    pub files: ComposeFiles,
    /// The data folder, given to Compose as `COHOST_DATA_DIR` (CTRL-STACK-063).
    pub data_dir: PathBuf,
    /// The app's version, given to Compose as `COHOST_VERSION` (CTRL-STACK-063).
    pub version: String,
    /// The process environment the command's environment is made from.
    pub env: BTreeMap<String, String>,
    pub on_path: Option<OnPath>,
    /// The observe-scope read of the `stack` section.
    pub observe: S,
    /// The GPU detection state; the process's shared one by default.
    pub gpu: Option<GpuState>,
}

impl<E, S> ComposeBuilderOptions<E, S> {
    /// The runtime copy every command runs in (CTRL-STACK-062): Compose's working directory, where `.env` is looked for.
    pub fn runtime_dir(&self) -> PathBuf {
        self.files.runtime_dir(
            &std::path::absolute(&self.data_dir).unwrap_or_else(|_| self.data_dir.clone()),
            &self.version,
        )
    }
}

const ISOLATION_VAR: &str = "COHOST_ISOLATION";
const KOKORO_VAR: &str = "KOKORO_IMAGE";
const SPEACHES_VAR: &str = "SPEACHES_IMAGE";
const DATA_DIR_VAR: &str = "COHOST_DATA_DIR";
const VERSION_VAR: &str = "COHOST_VERSION";
const SOURCE_DIR_VAR: &str = "COHOST_SOURCE_DIR";

/// The variables that name a path, listed in `WSLENV` with `/p` so interop translates them for a Windows program (CTRL-RUNTIME-012).
const PATH_VARS: [&str; 2] = [DATA_DIR_VAR, SOURCE_DIR_VAR];

/// The environment of a Compose process: `base` without any `COMPOSE_*` variable, with `vars` set over it; for a Windows executable
/// seen from WSL2 (`*.exe`) `WSLENV` lists every name of `vars` once, keeps its other entries and names no `COMPOSE_*` variable,
/// since interop forwards nothing else; for any executable no `COMPOSE_*` entry stays in `WSLENV`.
// @spec CTRL-STACK-036, CTRL-RUNTIME-012, CTRL-STACK-017, CTRL-STACK-063
pub fn compose_env(
    bin: &str,
    base: &BTreeMap<String, String>,
    vars: &[(&str, String)],
) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = base
        .iter()
        .filter(|(k, _)| !k.starts_with("COMPOSE_"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (k, v) in vars {
        out.insert(k.to_string(), v.clone());
    }
    let have: Vec<&str> = base
        .get("WSLENV")
        .map(String::as_str)
        .unwrap_or("")
        .split(':')
        .filter(|e| !e.is_empty() && !e.starts_with("COMPOSE_"))
        .collect();
    if !is_exe(bin) {
        if base.contains_key("WSLENV") {
            if have.is_empty() {
                out.remove("WSLENV");
            } else {
                out.insert("WSLENV".into(), have.join(":"));
            }
        }
        return out;
    }
    // An inherited entry of a path variable is dropped, so the variable is listed once and always with its `/p` translation.
    let have: Vec<&str> = have
        .into_iter()
        .filter(|e| !PATH_VARS.contains(&e.split('/').next().unwrap_or("")))
        .collect();
    let known: Vec<&str> = have
        .iter()
        .map(|e| e.split('/').next().unwrap_or(""))
        .collect();
    let mut names: Vec<&str> = have.clone();
    let flagged: Vec<String> = vars
        .iter()
        .map(|(k, _)| *k)
        .filter(|k| !known.contains(k))
        .map(|k| {
            if PATH_VARS.contains(&k) {
                format!("{k}/p")
            } else {
                k.to_string()
            }
        })
        .collect();
    names.extend(flagged.iter().map(String::as_str));
    if names.is_empty() {
        out.remove("WSLENV");
    } else {
        out.insert("WSLENV".into(), names.join(":"));
    }
    out
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StartOpts<'a> {
    /// The service the command names, whose profile joins the derived ones.
    pub named: Option<&'a str>,
    /// The isolation preset delivered as `COHOST_ISOLATION`.
    pub isolation: Option<&'a [(String, String)]>,
}

/// The one builder of every Docker Compose command (CTRL-STACK-031): the executable of CTRL-STACK-012, `compose`, `-f
/// docker-compose.yml`, `-f docker-compose.gpu.yml` where the overlay applies (CTRL-STACK-033), `-f docker-compose.build.yml` in the
/// checkout layout (CTRL-STACK-064), the profile flags of the command's scope (CTRL-STACK-032), then the command's own arguments; no
/// `--env-file` and no `-p`. Before each command it writes the runtime copy the command runs in (CTRL-STACK-062), and every command is
/// refused while `.env` exists there (CTRL-STACK-037). A refusal is the `Err` text.
// @spec CTRL-STACK-031, CTRL-STACK-032, CTRL-STACK-033, CTRL-STACK-035, CTRL-STACK-037, CTRL-STACK-012, CTRL-STACK-053
// @spec CTRL-STACK-062, CTRL-STACK-064, CTRL-STACK-001
pub struct ComposeBuilder<E, S> {
    exec: E,
    files: ComposeFiles,
    cwd: PathBuf,
    data_dir: PathBuf,
    version: String,
    env: BTreeMap<String, String>,
    on_path: OnPath,
    observe: S,
    gpu: GpuState,
}

impl<E: Exec, S: StackReader> ComposeBuilder<E, S> {
    pub fn new(o: ComposeBuilderOptions<E, S>) -> Self {
        let cwd = o.runtime_dir();
        Self {
            exec: o.exec,
            files: o.files,
            cwd,
            // COHOST_DATA_DIR is an absolute path (CTRL-STACK-063): a relative one is taken from the working directory.
            data_dir: std::path::absolute(&o.data_dir).unwrap_or(o.data_dir),
            version: o.version,
            env: o.env,
            on_path: o.on_path.unwrap_or_else(|| Box::new(on_path_default)),
            observe: o.observe,
            gpu: o.gpu.unwrap_or_else(process_gpu),
        }
    }

    /// The runtime copy every command runs in (CTRL-STACK-062).
    pub fn runtime_dir(&self) -> &std::path::Path {
        &self.cwd
    }

    /// Whether the builder serves the checkout layout, which builds the application images from the working tree (CTRL-STACK-064).
    /// The app's version, which names the installed runtime copy and labels every cohost image.
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn checkout(&self) -> bool {
        self.files.checkout.is_some()
    }

    /// Writes the runtime copy, then refuses while `.env` exists in it: what precedes every Compose command.
    // @spec CTRL-STACK-062, CTRL-STACK-037
    pub fn prepare(&self) -> Result<(), String> {
        if let Some(r) = self.dot_env_refusal() {
            return Err(r);
        }
        write_runtime_copy(&self.files, &self.cwd).map_err(|e| {
            slice_utf16(
                &format!("the Compose files cannot be copied to the data folder: {e}"),
                500,
            )
        })
    }

    /// The refusal while `.env` exists in the runtime copy (a file of any type, a link included); its contents are never read.
    // @spec CTRL-STACK-037
    pub fn dot_env_refusal(&self) -> Option<String> {
        let path = self.cwd.join(".env");
        match std::fs::symlink_metadata(&path) {
            Ok(_) => Some(format!(
                "{} exists: cohost reads no .env and Compose would apply it; delete it",
                path.display()
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(20) => {
                None
            } // ENOENT, ENOTDIR
            Err(e) => {
                let code = crate::util::errno_name(&e);
                Some(format!(
                    "{} cannot be inspected ({code}): cohost reads no .env and Compose would apply one; make it readable or delete it",
                    path.display()
                ))
            }
        }
    }

    /// The stack settings of an observe-scope command: the store's `stack` section, or every default when the store cannot be used;
    /// a read that fails otherwise is the command's failure, never a silent default.
    async fn observe_settings(&self) -> Result<StackSettings, String> {
        match self.observe.read().await {
            Ok(s) => Ok(s.unwrap_or(STACK_DEFAULTS)),
            Err(e) => {
                let first = e.split('\n').next().unwrap_or("");
                Err(slice_utf16(
                    &format!("the settings store cannot be read for the stack settings: {first}"),
                    500,
                ))
            }
        }
    }

    /// Runs the GPU detection again through the executable `stack` selects: at the start of each launch and rebuild.
    pub async fn detect_gpu(&self, stack: &StackSettings) {
        if stack.gpu != Gpu::Auto {
            return;
        }
        if let DockerBin::Found(bin) =
            resolve_docker_bin(stack.docker_bin, &self.env, &self.on_path)
        {
            // The detection runs in the runtime copy; a copy that cannot be written fails the command that follows.
            if self.prepare().is_err() {
                return;
            }
            let found = detect_gpu(&self.exec, &bin, &self.env, &self.cwd, &*self.on_path).await;
            self.gpu.set(&bin, found);
        }
    }

    /// Whether the GPU overlay applies: `on`, never `off`, and under `auto` the process's last detection (detecting first).
    async fn overlay(&self, stack: &StackSettings, bin: &str) -> bool {
        if stack.gpu != Gpu::Auto {
            self.gpu.clear(); // back under auto, the next command detects again
            return stack.gpu == Gpu::On;
        }
        if let Some(found) = self.gpu.get(bin) {
            return found;
        }
        let found = detect_gpu(&self.exec, bin, &self.env, &self.cwd, &*self.on_path).await;
        self.gpu.set(bin, found);
        found
    }

    async fn build<A: AsRef<str>>(
        &self,
        stack: &StackSettings,
        profiles: &[&str],
        args: &[A],
        isolation: Option<&[(String, String)]>,
    ) -> Result<ComposeCommand, String> {
        self.prepare()?;
        let bin = match resolve_docker_bin(stack.docker_bin, &self.env, &self.on_path) {
            DockerBin::Found(b) => b,
            DockerBin::Missing(d) => return Err(d),
        };
        let mut argv: Vec<String> = ["compose", "-f", "docker-compose.yml"]
            .map(String::from)
            .to_vec();
        if self.overlay(stack, &bin).await {
            argv.extend(["-f", "docker-compose.gpu.yml"].map(String::from));
        }
        if self.files.checkout.is_some() {
            argv.extend(["-f".to_string(), BUILD_OVERLAY.to_string()]);
        }
        let preset = match isolation {
            Some(o) => encode_isolation(&Overrides::from(o.to_vec())).map_err(|e| e.message)?,
            None => String::new(),
        };
        let mut vars = vec![
            (ISOLATION_VAR, preset),
            (KOKORO_VAR, stack.images.kokoro.clone()),
            (SPEACHES_VAR, stack.images.speaches.clone()),
            (DATA_DIR_VAR, self.data_dir.display().to_string()),
            (VERSION_VAR, self.version.clone()),
        ];
        // The development overlay's source, in the checkout layout alone; an installed app passes none (CTRL-STACK-064).
        if let Some(root) = &self.files.checkout {
            let root = std::path::absolute(root).unwrap_or_else(|_| root.clone());
            vars.push((SOURCE_DIR_VAR, root.display().to_string()));
        }
        let mut env = compose_env(&bin, &self.env, &vars);
        if self.files.checkout.is_none() {
            env.remove(SOURCE_DIR_VAR);
        }
        for p in profiles {
            argv.extend(["--profile".to_string(), p.to_string()]);
        }
        argv.extend(args.iter().map(|a| a.as_ref().to_string()));
        Ok(ComposeCommand {
            bin,
            args: argv,
            env,
        })
    }

    /// An observe-scope command (status, stop, a native restart, stop-all, the removal before `up`, `ps -q`): every profile, so it
    /// sees and acts on every container of the project whatever the settings now derive; the store's `stack` section, or its
    /// defaults when the store cannot be used.
    pub async fn observe<A: AsRef<str>>(&self, args: &[A]) -> Result<ComposeCommand, String> {
        // The `.env` refusal comes before the settings are read; `build` writes the copy.
        if let Some(r) = self.dot_env_refusal() {
            return Err(r);
        }
        let stack = self.observe_settings().await?;
        self.build(&stack, &COMPOSE_PROFILES, args, None).await
    }

    /// A start-scope command (`up`, a recreate, a one-shot's `run`): the profiles of the services `plan`
    /// derives on and, when `named` is a service whose profile is not among them, that profile too.
    pub async fn start<A: AsRef<str>>(
        &self,
        plan: &StartPlan,
        args: &[A],
        o: StartOpts<'_>,
    ) -> Result<ComposeCommand, String> {
        let mut profiles: Vec<&str> = OPTIONAL_SERVICES
            .iter()
            .filter(|s| {
                plan.derivation
                    .iter()
                    .any(|d| d.service == s.service && d.on)
            })
            .map(|s| s.profile)
            .collect();
        if let Some(own) = o.named.and_then(profile_of)
            && !profiles.contains(&own)
        {
            profiles.push(own);
        }
        self.build(&plan.stack, &profiles, args, o.isolation).await
    }

    /// A Docker command that is not a Compose command, with the executable an observe-scope command would use and the base environment.
    pub async fn docker(&self) -> Result<DockerCommand, String> {
        let stack = self.observe_settings().await?;
        match resolve_docker_bin(stack.docker_bin, &self.env, &self.on_path) {
            DockerBin::Found(bin) => Ok(DockerCommand {
                bin,
                env: self.env.clone(),
            }),
            DockerBin::Missing(d) => Err(d),
        }
    }
}
