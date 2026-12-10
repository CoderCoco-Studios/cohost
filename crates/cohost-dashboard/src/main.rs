//! `cohost-dashboard`: the dashboard server run headless. It parses its arguments and calls the library (DSRV-LAY-003).
use cohost_dashboard::args::parse_dashboard_args;
use cohost_dashboard::server::root_from_env;
use cohost_dashboard::{Options, StartError, start};
use std::process::ExitCode;

// @spec DSRV-LAY-002, DSRV-LAY-003, DASH-SRV-CTRL-012, DSRV-RTE-040, DSRV-RTE-041
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // An argument the dashboard does not take ends the process before the settings store is opened or anything is bound.
    let flags = match parse_dashboard_args(&args) {
        Ok(f) => f,
        Err(refused) => {
            eprint!("{}", refused.stderr_text());
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("dashboard: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        let mut options = Options::headless(flags);
        // The one place the real Docker CLI is named (DSRV-STK-002).
        options.stack = Some(cohost_dashboard::stack::StackConfig::process());
        // The conformance daemon names its root; the process takes one from nowhere else and from this variable only in a test run
        // (DSRV-RTE-040, DSRV-RTE-041).
        options.root = root_from_env(
            std::env::var_os("COHOST_TEST_ENV"),
            std::env::var_os("COHOST_TEST_ROOT"),
        );
        match start(options).await {
            Ok(_handle) => {
                // Signals and shutdown are DSRV-PROC-002; until then the server runs until it is killed.
                std::future::pending::<ExitCode>().await
            }
            Err(e @ StartError::Listen(_)) => {
                cohost_dashboard::fatal!("{e}");
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("dashboard: {e}");
                ExitCode::FAILURE
            }
        }
    })
}
