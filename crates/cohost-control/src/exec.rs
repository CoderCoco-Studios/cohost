//! How the control plane runs a program: an argv, never a shell (CTRL-STACK-001). The trait is the seam a test fakes; the process
//! implementation arrives with the runtime.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct ExecOptions {
    /// The whole environment of the child: nothing is inherited.
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecError {
    pub message: String,
    pub stdout: String,
    pub stderr: String,
    /// The exit status when the program ran and failed.
    pub code: Option<i32>,
}

impl ExecError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stdout: String::new(),
            stderr: String::new(),
            code: None,
        }
    }
}

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ExecError {}

pub trait Exec {
    /// Runs `file` with `args`; an `Err` is a program that could not start, timed out or exited non-zero.
    fn exec(
        &self,
        file: &str,
        args: &[String],
        opts: &ExecOptions,
    ) -> impl Future<Output = Result<ExecOutput, ExecError>> + Send;
}
