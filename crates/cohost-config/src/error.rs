//! The failure this crate reports and the JSON it crosses the napi boundary as (CORE-BND-002).

use serde::Serialize;

/// One fault of the configuration (`ConfigProblem` in the TypeScript package): the projection's path, the key's dotted path,
/// the message and its kind. No field carries a value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigProblem {
    pub file: String,
    pub path: String,
    pub message: String,
    pub kind: String,
}

/// A failure of this crate: a `kind` the TypeScript facade maps to an error class, a readable `message`, the system error
/// `code` when a system call failed, and the problem list where there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    pub kind: String,
    pub message: String,
    pub code: Option<String>,
    pub problems: Vec<ConfigProblem>,
}

impl CoreError {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_string(),
            message: message.into(),
            code: None,
            problems: Vec::new(),
        }
    }

    /// The JSON the wrapper throws as the message of its error.
    pub fn to_json(&self) -> String {
        encode_error(
            &self.kind,
            &self.message,
            self.code.as_deref(),
            &self.problems,
        )
    }
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for CoreError {}

#[derive(Serialize)]
struct ErrorJson<'a> {
    kind: &'a str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'a str>,
    #[serde(skip_serializing_if = "<[ConfigProblem]>::is_empty")]
    problems: &'a [ConfigProblem],
}

/// The JSON of a failure: `kind`, `message` and, where there are any, `code` and `problems`.
pub fn encode_error(
    kind: &str,
    message: &str,
    code: Option<&str>,
    problems: &[ConfigProblem],
) -> String {
    serde_json::to_string(&ErrorJson {
        kind,
        message,
        code,
        problems,
    })
    .expect("an error of strings encodes as JSON")
}

/// The name of a system error as Node gives it (`ENOENT`), for the codes callers test for; any other is `EIO`.
pub fn errno_name(err: &std::io::Error) -> &'static str {
    use std::io::ErrorKind::*;
    match err.kind() {
        NotFound => "ENOENT",
        PermissionDenied => "EACCES",
        AlreadyExists => "EEXIST",
        NotADirectory => "ENOTDIR",
        IsADirectory => "EISDIR",
        DirectoryNotEmpty => "ENOTEMPTY",
        _ => "EIO",
    }
}

impl From<std::io::Error> for CoreError {
    fn from(err: std::io::Error) -> Self {
        Self {
            kind: "io".into(),
            message: err.to_string(),
            code: Some(errno_name(&err).into()),
            problems: Vec::new(),
        }
    }
}
