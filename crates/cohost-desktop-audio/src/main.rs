//! The desktop audio capture helper: captures the desktop audio and posts clips to ears.

use std::io::{IsTerminal, Read};

use cohost_desktop_audio::app;
use cohost_desktop_audio::cli::{KeyInput, MAX_KEY_INPUT, Options};

/// Standard input for `--key-stdin`: never read while it is a terminal, and never past one byte
/// more than a key input may hold, so an endless input cannot hold the helper (EARS-SRC-021).
fn read_key_input() -> KeyInput {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return KeyInput::Terminal;
    }
    let mut bytes = Vec::new();
    match stdin
        .lock()
        .take(MAX_KEY_INPUT as u64 + 1)
        .read_to_end(&mut bytes)
    {
        Ok(_) => KeyInput::Piped(bytes),
        Err(e) => KeyInput::Unreadable(e.to_string()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let redis = std::env::var("REDIS_URL").ok();
    let mut env: Vec<(&str, &str)> = Vec::new();
    if let Some(v) = &redis {
        env.push(("REDIS_URL", v.as_str()));
    }
    let opts = match Options::parse(&refs, &env, read_key_input) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("cohost-desktop-audio: {e}");
            std::process::exit(2);
        }
    };
    std::process::exit(app::run(opts));
}
