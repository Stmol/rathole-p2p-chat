use std::time::Duration;

use clap::Parser;
use rathole::{
    application,
    cli::{Cli, Command},
};
use tokio::runtime::Runtime;

/// Parses the command line and hands control to the application orchestrator.
///
/// The binary does not own identity, storage, transport, or terminal state;
/// those responsibilities live in the library crate so they can be exercised
/// by unit and integration tests.
fn main() -> anyhow::Result<()> {
    run(Cli::parse(), Runtime::new()?)
}

fn run(cli: Cli, runtime: Runtime) -> anyhow::Result<()> {
    let discovery = uses_discovery(&cli);
    let result = runtime.block_on(application::run(cli));
    if discovery {
        // A timed-out DNS future can leave getaddrinfo running in the blocking
        // pool. Bound the exit wait without claiming to cancel the system call.
        runtime.shutdown_timeout(Duration::from_millis(100));
    }
    result
}

fn uses_discovery(cli: &Cli) -> bool {
    matches!(cli.command, None | Some(Command::Discover(_)))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn tui_uses_the_bounded_dns_shutdown_path() {
        assert!(uses_discovery(&Cli::parse_from(["rathole"])));
        assert!(!uses_discovery(&Cli::parse_from(["rathole", "account"])));
    }

    #[test]
    fn discovery_error_returns_while_blocking_work_is_still_pending() {
        let runtime = Runtime::new().unwrap();
        let (started, ready) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let watchdog = Duration::from_secs(5);
        let worker = runtime.spawn_blocking(move || {
            started.send(()).unwrap();
            blocked.recv_timeout(watchdog)
        });
        ready.recv_timeout(watchdog).unwrap();

        // Reject the relay before any network or profile access.
        let cli = Cli::parse_from([
            "rathole",
            "discover",
            "lookup",
            "alice@example.test",
            "--relay",
            "invalid",
        ]);
        assert!(run(cli, runtime).is_err());
        assert!(!worker.is_finished());
        release.send(()).unwrap();
    }
}
