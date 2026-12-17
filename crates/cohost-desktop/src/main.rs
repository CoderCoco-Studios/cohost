//! `cohost`, the app's one executable: it arms the process, builds the real `Deps` and runs `cohost_desktop::run::run` (DESK-LAY-001).
//! Every effect it names is a helper of the dashboard crate, so this file reads no environment variable and starts no process, and holds
//! no module and no test (DSRV-LOC-022).
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::helpers::HelpersConfig;
use cohost_dashboard::locations::helper_program_from_process_env;
use cohost_dashboard::locations::{
    given_from_process_env_and_app_root, process_test_run_redis_url,
};
use cohost_dashboard::logging::{Stderr, Stdout, warn_to_process_log};
use cohost_dashboard::programs::{process_args, program_on_path, spawn_with_address};
use cohost_dashboard::stack::StackConfig;
use cohost_dashboard::start::Shutdown;
use cohost_desktop::lifecycle::{PROBE_TIMEOUT_MS, STOP_TIMEOUT_SECS};
use cohost_desktop::opener::Opener;
use cohost_desktop::run::{Deps, run};
use std::sync::Arc;
use std::time::Duration;

/// The machine's programs, through the dashboard crate's helpers.
struct Machine;

impl Opener for Machine {
    fn exists(&self, program: &str) -> bool {
        program_on_path(program)
    }
    fn spawn(&self, program: &str, address: &str) -> std::io::Result<()> {
        spawn_with_address(program, address)
    }
}

// @spec DSRV-LOC-007, DSRV-LOC-021, DSRV-LOC-022, DSRV-ORD-001, DSRV-LAY-002, DSRV-RTE-040, DSRV-RTE-041, DSRV-LOC-004, DSRV-LOC-015
// @spec DSRV-PROC-002, DSRV-PROC-003, DSRV-PROC-004, DSRV-PROC-009, DSRV-PROC-011, DESK-LAY-001, DESK-LAY-002, DESK-PROC-001, DESK-PROC-019, DESK-PROC-022, DESK-PROC-023, DESK-PROC-025, DESK-PROC-026
fn main() {
    // SAFETY: the first statement of `main`: this process has one thread, so nothing else touches the environment (DESK-PROC-026).
    unsafe { cohost_dashboard::programs::set_wsl_graphics_defaults_first_in_main() };
    let args = process_args();
    cohost_dashboard::locations::arm_process_defaults_binary_main_only();
    // A `COHOST_APP_ROOT` that names no directory ends the start before the port is probed, the store opened or a listener bound
    // (DESK-PROC-023).
    let given = match given_from_process_env_and_app_root() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("cohost: {e}");
            std::process::exit(1);
        }
    };
    // The unpacked folders of earlier builds go on a thread of their own, which nothing waits for (DESK-PROC-025).
    cohost_dashboard::programs::remove_stale_unpacked(
        cohost_dashboard::logging::warn_to_process_log,
    );
    // With the window layer the toolkit owns this (the main) thread and the closure runs on another; without it the closure runs here.
    let status = cohost_desktop::run_with_window_layer(move |window| {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                eprintln!("cohost: cannot start the runtime: {e}");
                return 1;
            }
        };
        let status = cohost_dashboard::start::run_to_status(|| {
            runtime.block_on(async {
                let shutdown = match Shutdown::os_and_manual() {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("cohost: cannot handle signals: {e}");
                        return 1;
                    }
                };
                run(
                    &args,
                    Deps {
                        default_port: cohost_desktop::instance::schema_default_port(),
                        given: given.clone(),
                        env: None,
                        lan_host: None,
                        log: cohost_dashboard::Log::Process,
                        feed: FeedConfig {
                            redis_url: process_test_run_redis_url(),
                            ..FeedConfig::default()
                        },
                        stack: Some(Arc::new(StackConfig::process)),
                        // The desktop audio helper, started by the real runner; a test run names its program under its own
                        // root (dashboard-server DSRV-HLP-002, DSRV-HLP-003).
                        helpers: Some(
                            HelpersConfig::process().at(helper_program_from_process_env()),
                        ),
                        window,
                        opener: Arc::new(Machine),
                        stdout: Arc::new(Stdout),
                        stderr: Arc::new(Stderr),
                        log_warn: Arc::new(warn_to_process_log),
                        shutdown,
                        probe_limit: Duration::from_millis(PROBE_TIMEOUT_MS),
                        stop_limit: Duration::from_secs(STOP_TIMEOUT_SECS),
                    },
                )
                .await
            })
        });
        // The runtime is not dropped: a destructor would cancel its tasks, and a command a task waits for would be killed with it
        // (DSRV-PROC-003, DSRV-PROC-009), and would wait for a blocking call that never returns (a close dialog nobody answers).
        // The process ends right after; every log line was written as it was made.
        std::mem::forget(runtime);
        status
    });
    // The standard streams are flushed.
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
    }
    std::process::exit(i32::from(u8::try_from(status).unwrap_or(1)))
}
