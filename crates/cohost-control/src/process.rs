//! The process implementation of `Exec` (CTRL-STACK-021): a program run by its argv with no shell, its output forwarded as it arrives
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
    fn push(&mut self, chunk: &str, keep_tail: bool) {
        self.text.push_str(chunk);
        self.units += chunk.chars().map(char::len_utf16).sum::<usize>();
        if keep_tail {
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
        } else if self.text.len() > MAX_BUFFER {
            self.overflowed = true;
        }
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
        loop {
            match std::str::from_utf8(&self.held) {
                Ok(s) => {
                    out.push_str(s);
                    self.held.clear();
                    return out;
                }
                Err(e) => {
                    let (good, rest) = self.held.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(good).unwrap_or(""));
                    match e.error_len() {
                        // An incomplete character at the end: wait for the rest of it.
                        None => {
                            self.held = rest.to_vec();
                            return out;
                        }
                        Some(n) => {
                            out.push('\u{FFFD}');
                            self.held = rest[n..].to_vec();
                        }
                    }
                }
            }
        }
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
) {
    let mut buf = vec![0u8; 16 * 1024];
    let mut dec = Utf8Chunks::default();
    let emit = |s: &str| {
        if s.is_empty() {
            return;
        }
        tail.lock().unwrap().push(s, on_output.is_some());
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

fn signal_name(n: i32) -> String {
    match n {
        1 => "SIGHUP".into(),
        2 => "SIGINT".into(),
        3 => "SIGQUIT".into(),
        6 => "SIGABRT".into(),
        9 => "SIGKILL".into(),
        11 => "SIGSEGV".into(),
        13 => "SIGPIPE".into(),
        14 => "SIGALRM".into(),
        15 => "SIGTERM".into(),
        n => format!("SIG{n}"),
    }
}

fn send(pid: Option<u32>, sig: i32) {
    if let Some(pid) = pid {
        // SAFETY: `kill` takes a pid and a signal number and touches no memory of ours.
        unsafe { libc::kill(pid as i32, sig) };
    }
}

impl Exec for ProcessExec {
    // @spec CTRL-STACK-021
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
        tokio::spawn(async move {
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
        let readers = [
            tokio::spawn(read_stream(
                child.stdout.take().unwrap(),
                OutputStream::Stdout,
                tails[0].clone(),
                opts.on_output.clone(),
            )),
            tokio::spawn(read_stream(
                child.stderr.take().unwrap(),
                OutputStream::Stderr,
                tails[1].clone(),
                opts.on_output.clone(),
            )),
        ];

        let timeout = tokio::time::sleep(Duration::from_millis(
            opts.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        ));
        tokio::pin!(timeout);
        let mut timed_out = false;
        let status = tokio::select! {
            s = child.wait() => s,
            _ = &mut timeout => {
                timed_out = true;
                send(pid, libc::SIGTERM);
                tokio::select! {
                    s = child.wait() => s,
                    _ = tokio::time::sleep(Duration::from_millis(self.kill_grace_ms)) => {
                        send(pid, libc::SIGKILL);
                        child.wait().await
                    }
                }
            }
        };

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
        if status.success() && !timed_out && !overflowed {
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
            killed: timed_out,
        })
    }
}
