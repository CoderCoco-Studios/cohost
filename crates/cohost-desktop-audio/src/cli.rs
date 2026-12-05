//! Flags, environment and listener key of the helper (EARS-SRC-015, EARS-SRC-017, EARS-SRC-018, EARS-SRC-021).

use std::fmt;
use std::str::FromStr;

use crate::clip::ClipConfig;
use crate::post::{DEFAULT_URL, parse_http_target};

pub const DEFAULT_REDIS_URL: &str = "redis://127.0.0.1:6379";
pub const DEFAULT_PREFIX: &str = "cohost";
/// Upper bounds on the clip cut. A silence longer than 10 s never closes a useful clip, and a clip
/// over 60 s is far past what ears transcribes in one request.
pub const MAX_SILENCE_MS: u32 = 10_000;
pub const MAX_CLIP_MS: u32 = 60_000;
/// The largest magnitude a sample can have is 32768; a level above 32767 makes nothing audible.
pub const MAX_SILENCE_LEVEL: u16 = 32_767;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub url: String,
    pub redis_url: String,
    pub prefix: String,
    pub clip: ClipConfig,
    /// The ears listener key read from standard input: the bearer of every `POST /audio`.
    pub key: String,
    pub device: Option<String>,
    /// Problems that do not stop the helper, for the caller to log.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

fn env_value(env: &[(&str, &str)], key: &str) -> Option<String> {
    env.iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| (*v).to_string())
}

fn number<T: FromStr>(flag: &str, raw: &str) -> Result<T, UsageError> {
    raw.parse()
        .map_err(|_| UsageError(format!("{flag} needs a number, got {raw:?}")))
}

fn bounded(flag: &str, value: u32, min: u32, max: u32) -> Result<u32, UsageError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(UsageError(format!(
            "{flag} must be between {min} and {max}, got {value}"
        )))
    }
}

/// The most standard input may hold: a key is 64 characters, so anything longer is not one.
pub const MAX_KEY_INPUT: usize = 4096;

/// The two ways to hand the helper its key, named by every message about a missing one.
const KEY_REMEDY: &str = "start the helper with mise run desktop-audio, or pipe the key to it: mise run config:listener-key | cohost-desktop-audio --key-stdin";

/// What standard input gave when `--key-stdin` asked for the listener key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyInput {
    /// Standard input is a terminal: nothing was read, and the helper does not prompt.
    Terminal,
    /// Standard input read to its end, or to one byte past [`MAX_KEY_INPUT`].
    Piped(Vec<u8>),
    /// The read failed, with the cause.
    Unreadable(String),
}

/// The listener key in `input`: a leading UTF-8 byte order mark and surrounding whitespace
/// removed, then exactly 64 lowercase hex characters, the form ears accepts (EARS-SRC-013).
/// No message repeats what was read.
// @spec EARS-SRC-021
pub fn listener_key_from(input: KeyInput) -> Result<String, UsageError> {
    let bytes = match input {
        KeyInput::Terminal => {
            return Err(UsageError(format!(
                "--key-stdin reads the listener key from a pipe, but standard input is a terminal and the helper does not ask for the key: {KEY_REMEDY}"
            )));
        }
        KeyInput::Unreadable(cause) => {
            return Err(UsageError(format!(
                "could not read the listener key from standard input: {cause}"
            )));
        }
        KeyInput::Piped(bytes) => bytes,
    };
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let key = text.trim_ascii();
    if key.is_empty() {
        return Err(UsageError(
            "standard input held no listener key: the command piped to the helper printed no key (run mise run config:listener-key on its own to see why)"
                .into(),
        ));
    }
    let is_key = bytes.len() <= MAX_KEY_INPUT
        && key.len() == 64
        && key
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b));
    if !is_key {
        return Err(UsageError(
            "standard input did not hold a listener key: it must be 64 lowercase hex characters, the output of mise run config:listener-key and nothing else"
                .into(),
        ));
    }
    Ok(String::from_utf8_lossy(key).into_owned())
}

impl Options {
    /// Parses `args` (without the program name). `env` holds `REDIS_URL` when set; a flag wins
    /// over it and an empty value counts as unset. `read_key` reads standard input and is called
    /// only when `--key-stdin` was given and every flag is valid. Any problem, a missing or
    /// malformed listener key included, is a [`UsageError`], so the helper exits before it
    /// captures or posts anything. No credential comes from `args` or `env`.
    // @spec EARS-SRC-015, EARS-SRC-017, EARS-SRC-018, EARS-SRC-021
    pub fn parse(
        args: &[&str],
        env: &[(&str, &str)],
        read_key: impl FnOnce() -> KeyInput,
    ) -> Result<Self, UsageError> {
        let mut url = DEFAULT_URL.to_string();
        let mut prefix = DEFAULT_PREFIX.to_string();
        let mut redis_flag = None;
        let mut key_stdin = false;
        let mut allow_remote = false;
        let mut device = None;
        let mut clip = ClipConfig::default();

        let mut rest = args.iter().copied();
        while let Some(flag) = rest.next() {
            if flag == "--allow-remote" {
                allow_remote = true;
                continue;
            }
            if flag == "--key-stdin" {
                key_stdin = true;
                continue;
            }
            let mut value = || {
                rest.next()
                    .map(str::to_string)
                    .ok_or_else(|| UsageError(format!("{flag} needs a value")))
            };
            match flag {
                "--url" => url = value()?,
                "--redis-url" => redis_flag = Some(value()?),
                "--prefix" => prefix = value()?,
                "--silence-ms" => {
                    let v = number(flag, &value()?)?;
                    clip.silence_ms = bounded(flag, v, 1, MAX_SILENCE_MS)?;
                }
                "--max-clip-ms" => {
                    let v = number(flag, &value()?)?;
                    clip.max_clip_ms = bounded(flag, v, 1, MAX_CLIP_MS)?;
                }
                "--silence-level" => {
                    let v: u16 = number(flag, &value()?)?;
                    if v > MAX_SILENCE_LEVEL {
                        return Err(UsageError(format!(
                            "{flag} must be at most {MAX_SILENCE_LEVEL}, got {v}"
                        )));
                    }
                    clip.silence_level = v;
                }
                "--device" => device = Some(value()?).filter(|d: &String| !d.is_empty()),
                other => return Err(UsageError(format!("unknown option {other}"))),
            }
        }

        if prefix.is_empty() {
            return Err(UsageError("--prefix must not be empty".into()));
        }
        let target = parse_http_target(&url).map_err(|e| UsageError(format!("--url: {e}")))?;

        let redis_url = redis_flag
            .filter(|u| !u.is_empty())
            .or_else(|| env_value(env, "REDIS_URL").filter(|u| !u.is_empty()))
            .unwrap_or_else(|| DEFAULT_REDIS_URL.to_string());

        let mut warnings = Vec::new();
        if !target.is_loopback() {
            if !allow_remote {
                return Err(UsageError(format!(
                    "--url names {}, which is not a loopback address: the listener key would cross the network in clear text over http; pass --allow-remote to send it anyway",
                    target.host
                )));
            }
            warnings.push(format!(
                "--url is not a loopback address: the listener key travels unencrypted to {} over http",
                target.host
            ));
        }
        if !key_stdin {
            return Err(UsageError(format!("no listener key: {KEY_REMEDY}")));
        }
        let key = listener_key_from(read_key())?;
        Ok(Self {
            url,
            redis_url,
            prefix,
            clip,
            key,
            device,
            warnings,
        })
    }
}
