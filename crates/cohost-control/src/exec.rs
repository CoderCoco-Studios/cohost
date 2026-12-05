//! How the control plane runs a program: an argv, never a shell (CTRL-STACK-001). The trait is the seam a test fakes; `ProcessExec` is
//! the implementation (CTRL-STACK-021).

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

/// The stream an output chunk came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

impl OutputStream {
    pub fn as_str(self) -> &'static str {
        match self {
            OutputStream::Stdout => "stdout",
            OutputStream::Stderr => "stderr",
        }
    }
}

/// Called with each chunk of output as it arrives, with the stream it came from.
pub type OnOutput = Arc<dyn Fn(&str, OutputStream) + Send + Sync>;

#[derive(Clone, Default)]
pub struct ExecOptions {
    /// The whole environment of the child: nothing is inherited.
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub timeout_ms: Option<u64>,
    /// Written to the child's standard input, which is then closed: a credentials message goes here and never in an argument or the
    /// environment (STORE-DLV-001).
    pub input: Option<String>,
    /// With it, each chunk of standard output and standard error is passed on as it arrives and only the last 64 KiB of each stream
    /// is kept for the result (CTRL-STACK-021).
    pub on_output: Option<OnOutput>,
}

impl std::fmt::Debug for ExecOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExecOptions")
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .field("timeout_ms", &self.timeout_ms)
            .field("input", &self.input.as_ref().map(|_| "…"))
            .field("on_output", &self.on_output.as_ref().map(|_| "…"))
            .finish()
    }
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
    /// The exit status when the program ran and exited.
    pub code: Option<i32>,
    /// The signal that ended it (`SIGTERM`), when one did.
    pub signal: Option<String>,
    /// True when the timeout ended it.
    pub killed: bool,
}

impl ExecError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stdout: String::new(),
            stderr: String::new(),
            code: None,
            signal: None,
            killed: false,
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

pub use crate::process::ProcessExec;
