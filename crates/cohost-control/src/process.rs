//! The process implementation of `Exec` (CTRL-STACK-021, CTRL-STACK-055 to -057): a program run by its argv with no shell, its output forwarded as it arrives
//! and only a tail of each stream kept, so a long image build never fills memory and a build helper that holds the output pipes open
//! cannot hold the caller (or the lifecycle lock it holds) for ever.

use crate::exec::{Exec, ExecError, ExecOptions, ExecOutput, OnOutput, OutputStream};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// How much of each stream a streamed exec keeps for its result, in UTF-16 units.
pub const STREAM_TAIL_CHARS: usize = 65_536;
/// How long after SIGTERM at its timeout an exec waits before it sends SIGKILL.
pub const KILL_GRACE_MS: u64 = 10_000;
/// How long after the process exits an exec waits for its output pipes to close before it settles anyway.
pub const CLOSE_GRACE_MS: u64 = 2_000;
/// The timeout of a command that names none.
pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
/// How much a buffered command (one with no `on_output`) may print on one stream.
const MAX_BUFFER: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct ProcessExec {
    pub kill_grace_ms: u64,
    pub close_grace_ms: u64,
}

impl Default for ProcessExec {
    fn default() -> Self {
        Self::new(KILL_GRACE_MS, CLOSE_GRACE_MS)
    }
}

impl ProcessExec {
    pub fn new(kill_grace_ms: u64, close_grace_ms: u64) -> Self {
        Self {
            kill_grace_ms,
            close_grace_ms,
        }
    }
}

/// The text a stream has produced so far: all of it (a buffered command) or its last `STREAM_TAIL_CHARS` units.
#[derive(Default)]
struct Tail {
    text: String,
    units: usize,
    overflowed: bool,
}

impl Tail {
    /// Appends `chunk`; true when a buffered stream (`keep_tail` false) has reached its cap, in which case the excess is not kept.
    fn push(&mut self, chunk: &str, keep_tail: bool) -> bool {
        let n: usize = chunk.chars().map(char::len_utf16).sum();
        if !keep_tail {
            if self.overflowed || self.units + n > MAX_BUFFER {
                self.overflowed = true;
                return true;
            }
            self.text.push_str(chunk);
            self.units += n;
            return false;
        }
        self.text.push_str(chunk);
        self.units += n;
        if self.units > STREAM_TAIL_CHARS {
            let skip = self.units - STREAM_TAIL_CHARS;
            let mut dropped = 0;
            let cut = self
                .text
                .char_indices()
                .find(|(_, c)| {
                    let past = dropped >= skip;
                    if !past {
                        dropped += c.len_utf16();
                    }
                    past
                })
                .map(|(i, _)| i)
                .unwrap_or(self.text.len());
            self.text.drain(..cut);
            self.units = self.text.chars().map(char::len_utf16).sum();
        }
        false
    }
}

/// Decodes a byte stream as UTF-8 a chunk at a time, holding the bytes of a character that a read ended in the middle of.
#[derive(Default)]
struct Utf8Chunks {
    held: Vec<u8>,
}

impl Utf8Chunks {
    fn decode(&mut self, bytes: &[u8]) -> String {
        self.held.extend_from_slice(bytes);
        let mut out = String::new();
        let mut at = 0;
        loop {
            match std::str::from_utf8(&self.held[at..]) {
                Ok(s) => {
                    out.push_str(s);
                    at = self.held.len();
                    break;
                }
                Err(e) => {
                    let good = at + e.valid_up_to();
                    out.push_str(std::str::from_utf8(&self.held[at..good]).unwrap_or(""));
                    match e.error_len() {
                        // An incomplete character at the end: wait for the rest of it.
                        None => {
                            at = good;
                            break;
                        }
                        Some(n) => {
                            out.push('\u{FFFD}');
                            at = good + n;
                        }
                    }
                }
            }
        }
        self.held.drain(..at);
        out
    }

    fn finish(&mut self) -> String {
        if self.held.is_empty() {
            String::new()
        } else {
            String::from_utf8_lossy(&std::mem::take(&mut self.held)).into_owned()
        }
    }
}

async fn read_stream<R: tokio::io::AsyncRead + Unpin>(
    mut r: R,
    which: OutputStream,
    tail: Arc<Mutex<Tail>>,
    on_output: Option<OnOutput>,
    overflow: Arc<tokio::sync::Notify>,
) {
    let mut buf = vec![0u8; 16 * 1024];
    let mut dec = Utf8Chunks::default();
    let emit = |s: &str| {
        if s.is_empty() {
            return;
        }
        if tail.lock().unwrap().push(s, on_output.is_some()) {
            overflow.notify_one();
            return;
        }
        if let Some(f) = &on_output {
            // A progress callback must not fail the command.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(s, which)));
        }
    };
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => emit(&dec.decode(&buf[..n])),
        }
    }
    emit(&dec.finish());
}

/// The name of a Linux signal, as Node reports it.
fn signal_name(n: i32) -> String {
    const NAMES: [&str; 32] = [
        "",
        "SIGHUP",
        "SIGINT",
        "SIGQUIT",
        "SIGILL",
        "SIGTRAP",
        "SIGABRT",
        "SIGBUS",
        "SIGFPE",
        "SIGKILL",
        "SIGUSR1",
        "SIGSEGV",
        "SIGUSR2",
        "SIGPIPE",
        "SIGALRM",
        "SIGTERM",
        "SIGSTKFLT",
        "SIGCHLD",
        "SIGCONT",
        "SIGSTOP",
        "SIGTSTP",
        "SIGTTIN",
        "SIGTTOU",
        "SIGURG",
        "SIGXCPU",
        "SIGXFSZ",
        "SIGVTALRM",
        "SIGPROF",
        "SIGWINCH",
        "SIGIO",
        "SIGPWR",
        "SIGSYS",
    ];
    match usize::try_from(n).ok().and_then(|i| NAMES.get(i)) {
        Some(name) if !name.is_empty() => (*name).to_string(),
        _ => format!("SIG{n}"),
    }
}

/// Aborts the tasks it holds when dropped, so a cancelled exec leaves no reader or writer behind.
pub(crate) struct AbortOnDrop(pub(crate) Vec<tokio::task::AbortHandle>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for h in &self.0 {
            h.abort();
        }
    }
}

/// SIGTERM, then SIGKILL after `grace_ms` unless the process has exited by then; the exit is checked first at every step. The flag says
/// whether a signal was sent at all: a process that had already exited was not killed.
async fn terminate(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    grace_ms: u64,
) -> std::io::Result<(std::process::ExitStatus, bool)> {
    if let Some(s) = child.try_wait()? {
        return Ok((s, false));
    }
    send(pid, libc::SIGTERM);
    tokio::select! {
        biased;
        s = child.wait() => s.map(|s| (s, true)),
        _ = tokio::time::sleep(Duration::from_millis(grace_ms)) => {
            send(pid, libc::SIGKILL);
            child.wait().await.map(|s| (s, true))
        }
    }
}

fn send(pid: Option<u32>, sig: i32) {
    if let Some(pid) = pid {
        // SAFETY: `kill` takes a pid and a signal number and touches no memory of ours.
        unsafe { libc::kill(pid as i32, sig) };
    }
}

impl Exec for ProcessExec {
    // @spec CTRL-STACK-021, CTRL-STACK-055, CTRL-STACK-056, CTRL-STACK-057
    async fn exec(
        &self,
        file: &str,
        args: &[String],
        opts: &ExecOptions,
    ) -> Result<ExecOutput, ExecError> {
        use std::os::unix::process::ExitStatusExt;
        let mut cmd = Command::new(file);
        cmd.args(args)
            .env_clear()
            .envs(&opts.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if !opts.cwd.as_os_str().is_empty() {
            cmd.current_dir(&opts.cwd);
        }
        let command_line = format!("{file} {}", args.join(" "));
        let mut child = cmd
            .spawn()
            .map_err(|e| ExecError::new(format!("spawn {file} failed: {e}")))?;
        let pid = child.id();

        // The input goes to standard input only; a program that exits before reading it reports its own failure.
        let stdin = child.stdin.take();
        let input = opts.input.clone();
        let stdin_task = tokio::spawn(async move {
            if let Some(mut s) = stdin {
                if let Some(text) = input {
                    let _ = s.write_all(text.as_bytes()).await;
                }
                let _ = s.shutdown().await;
            }
        });

        let tails = [
            Arc::new(Mutex::new(Tail::default())),
            Arc::new(Mutex::new(Tail::default())),
        ];
        let overflow = Arc::new(tokio::sync::Notify::new());
        let readers = [
            tokio::spawn(read_stream(
                child.stdout.take().unwrap(),
                OutputStream::Stdout,
                tails[0].clone(),
                opts.on_output.clone(),
                overflow.clone(),
            )),
            tokio::spawn(read_stream(
                child.stderr.take().unwrap(),
                OutputStream::Stderr,
                tails[1].clone(),
                opts.on_output.clone(),
                overflow.clone(),
            )),
        ];

        let timeout = tokio::time::sleep(Duration::from_millis(
            opts.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        ));
        tokio::pin!(timeout);
        let mut timed_out = false;
        let mut capped = false;
        let _guard = AbortOnDrop(vec![
            stdin_task.abort_handle(),
            readers[0].abort_handle(),
            readers[1].abort_handle(),
        ]);
        let status = tokio::select! {
            biased;
            s = child.wait() => s,
            _ = overflow.notified() => {
                capped = true;
                terminate(&mut child, pid, self.kill_grace_ms).await.map(|(s, _)| s)
            }
            _ = &mut timeout => {
                // A process that exited before the signal could be sent was not timed out, whatever the order of the two events.
                terminate(&mut child, pid, self.kill_grace_ms).await.map(|(s, signalled)| {
                    timed_out = signalled;
                    s
                })
            }
        };
        stdin_task.abort();

        // The process has ended; a program it started can still hold the pipes, so wait only a while for them to close.
        let aborts: Vec<_> = readers.iter().map(|r| r.abort_handle()).collect();
        let joined = async {
            for r in readers {
                let _ = r.await;
            }
        };
        if tokio::time::timeout(Duration::from_millis(self.close_grace_ms), joined)
            .await
            .is_err()
        {
            for a in aborts {
                a.abort();
            }
        }
        let (stdout, stderr, overflowed) = {
            let a = tails[0].lock().unwrap();
            let b = tails[1].lock().unwrap();
            (a.text.clone(), b.text.clone(), a.overflowed || b.overflowed)
        };

        let status = status.map_err(|e| ExecError {
            stdout: stdout.clone(),
            stderr: stderr.clone(),
            ..ExecError::new(format!("{command_line}: {e}"))
        })?;
        // A buffered command follows Node's `execFile`: status 0 with no signal succeeded, even if the timeout signal was sent in the moment
        // before it exited. A streamed one follows the TypeScript streaming exec, which counts any exit after the timeout fired as a timeout.
        let streamed = opts.on_output.is_some();
        if status.success() && !overflowed && !(streamed && timed_out) {
            return Ok(ExecOutput { stdout, stderr });
        }
        let signal = status.signal().map(signal_name);
        let why = if overflowed {
            "maxBuffer exceeded".to_string()
        } else if timed_out {
            "timed out".to_string()
        } else if let Some(s) = &signal {
            s.clone()
        } else {
            format!("exit {}", status.code().unwrap_or(-1))
        };
        Err(ExecError {
            message: format!("Command failed: {command_line} ({why})"),
            stdout,
            stderr,
            code: status.code(),
            signal,
            killed: timed_out || capped,
        })
    }
}
