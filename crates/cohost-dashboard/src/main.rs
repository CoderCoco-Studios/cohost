//! `cohost-dashboard`: the dashboard server run headless. It parses its arguments and calls the library (DSRV-LAY-003).
use cohost_dashboard::Options;
use cohost_dashboard::args::parse_dashboard_args;
use cohost_dashboard::locations::{given_from_env, test_run_redis_url};
use cohost_dashboard::stack::StackConfig;
use cohost_dashboard::start::{Shutdown, StartOptions, Started, start_dashboard};
use std::process::ExitCode;
use std::sync::Arc;

// @spec DSRV-LAY-002, DSRV-LAY-003, DASH-SRV-CTRL-012, DSRV-RTE-040, DSRV-RTE-041, DSRV-LOC-004, DSRV-LOC-007, DSRV-LOC-015, DSRV-PROC-002, DSRV-PROC-003, DSRV-PROC-004, DSRV-PROC-009, DSRV-PROC-011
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
    // The one place the process is armed: from here the start path may resolve the process's default locations and build the real
    // Docker executor, under the rules of a test run (DSRV-LOC-007).
    cohost_dashboard::locations::arm_process_defaults_binary_main_only();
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
    let code = cohost_dashboard::start::run_to_status(|| {
        runtime.block_on(async {
            let mut options = Options::headless(flags);
            // The conformance daemon names one root and every location derives from it; the process takes none from anywhere else and
            // reads the variable only in a test run (DSRV-LOC-004, DSRV-RTE-040, DSRV-RTE-041).
            let given = given_from_env(
                std::env::var_os("COHOST_TEST_ENV"),
                std::env::var_os("COHOST_TEST_ROOT"),
            );
            options.root = given.root;
            options.data_dir = given.data_dir;
            options.key_file = given.key_file;
            options.ui_dir = given.ui_dir;
            options.docs_dir = given.docs_dir;
            // A test run names its bus: the Redis the caller passed, or an address that refuses (DSRV-LOC-015).
            options.feed.redis_url = test_run_redis_url(
                std::env::var_os("COHOST_TEST_ENV"),
                std::env::var_os("REDIS_URL"),
            );
            let shutdown = match Shutdown::os() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("dashboard: cannot handle signals: {e}");
                    return 1;
                }
            };
            let started = start_dashboard(StartOptions {
                options,
                env: None,
                // The one place the real Docker CLI is named (DSRV-STK-002), for normal operation and for recovery mode's Stop alike.
                stack: Some(Arc::new(StackConfig::process)),
                shutdown: Some(shutdown),
                notice: None,
                on_recovery: None,
            })
            .await;
            // The library names no exit status (DSRV-EMB-015); this binary's own rule: 0 after a clean stop or a shutdown, 1 after a
            // refusal or a bind failure that the library has already logged.
            match started {
                Started::Running(running) => {
                    running.until_shutdown().await;
                    0
                }
                Started::Stopped(_) => 0,
                Started::Failed(_) => 1,
            }
        })
    });
    // The process ends here as Node's `runShutdown` ends with `process.exit(0)`: the status is the sequence's, and the runtime is neither
    // shut down nor dropped. A destructor of the runtime would cancel its tasks, and a command a task is waiting for would be killed with
    // it (the control crate's executor kills its child when the command's future is dropped), where Node leaves the `docker compose` it
    // started running; a child's standard input closes with the process (DSRV-PROC-003, DSRV-PROC-009). Every log line was written by
    // the sink as it was made, and standard output and error are flushed here, so nothing is lost by not unwinding.
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
    }
    std::process::exit(i32::from(u8::try_from(code).unwrap_or(1)))
}
