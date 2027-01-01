//! Owns terminal modes independently of the fallible Ratatui backend.

use std::io::{self, Write};

use anyhow::Result;
use crossterm::{
    cursor::Show,
    event::{DisableBracketedPaste, EnableBracketedPaste},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};

pub(super) fn run(body: impl FnOnce() -> Result<()>) -> Result<()> {
    enable_raw_mode().map_err(|error| {
        anyhow::anyhow!(
            "Enable terminal raw mode: {}. Use an interactive terminal.",
            error.kind()
        )
    })?;
    with_raw_terminal(io::stdout(), disable_raw_mode, || {
        body().map_err(|error| {
            let kind = error
                .downcast_ref::<io::Error>()
                .map(|error| error.kind().to_string())
                .unwrap_or_else(|| "backend failure".into());
            anyhow::anyhow!("Terminal input or display failed: {kind}")
        })
    })
}

fn with_raw_terminal(
    output: impl Write,
    reset: impl FnOnce() -> io::Result<()>,
    body: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut guard = TerminalGuard {
        output,
        reset: Some(reset),
    };
    let result = execute!(guard.output, EnterAlternateScreen, EnableBracketedPaste)
        .map_err(|error| {
            anyhow::anyhow!(
                "enter alternate screen and enable bracketed paste: {}",
                error.kind()
            )
        })
        .and_then(|()| body());
    guard.restore(result)
}

struct TerminalGuard<W: Write, F: FnOnce() -> io::Result<()>> {
    output: W,
    reset: Option<F>,
}

impl<W: Write, F: FnOnce() -> io::Result<()>> TerminalGuard<W, F> {
    fn restore(&mut self, mut result: Result<()>) -> Result<()> {
        let Some(reset) = self.reset.take() else {
            return result;
        };
        // A failed command in a single execute! batch skips all later commands.
        for (operation, step) in [
            (
                "disable bracketed paste",
                execute!(self.output, DisableBracketedPaste),
            ),
            (
                "leave alternate screen",
                execute!(self.output, LeaveAlternateScreen),
            ),
            ("show cursor", execute!(self.output, Show)),
            ("disable raw mode", reset()),
        ] {
            if let Err(error) = step {
                let error = anyhow::anyhow!("{operation}: {}. Reset the terminal.", error.kind());
                result = match result {
                    Ok(()) => Err(error),
                    Err(original) => Err(original.context(format!("{error:#}"))),
                };
            }
        }
        result
    }
}

impl<W: Write, F: FnOnce() -> io::Result<()>> Drop for TerminalGuard<W, F> {
    fn drop(&mut self) {
        if let Err(error) = self.restore(Ok(())) {
            // Stderr may also be unavailable during unwinding.
            let _ = writeln!(
                io::stderr(),
                "Terminal restoration failed. Reset the terminal."
            );
            crate::logging::log_warn(
                "tui",
                "terminal_restore_failed",
                crate::logging::LogFields::default().error(error),
            );
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    const SESSION: &[u8] = b"\x1b[?1049h\x1b[?2004h\x1b[?2004l\x1b[?1049l\x1b[?25h";

    #[test]
    fn failed_startup_preserves_both_errors_and_restores_screen_once() {
        let mut output = Vec::new();
        let error = with_raw_terminal(
            &mut output,
            || Err(io::Error::other("raw reset failed")),
            || anyhow::bail!("backend failed"),
        )
        .unwrap_err();
        let report = format!("{error:#}");
        assert!(report.contains("backend failed"), "{report}");
        assert!(
            report.contains("disable raw mode") && !report.contains("raw reset failed"),
            "{report}"
        );
        assert_eq!(output, SESSION);
    }

    #[test]
    fn broken_output_still_resets_raw_mode_before_returning() {
        let mut restored = false;
        let error = with_raw_terminal(
            &mut [0_u8; 1][..],
            || {
                restored = true;
                Ok(())
            },
            || panic!("startup should fail before entering the loop"),
        )
        .unwrap_err();
        assert!(restored);
        let report = format!("{error:#}");
        for operation in [
            "enter alternate screen",
            "disable bracketed paste",
            "leave alternate screen",
            "show cursor",
        ] {
            assert!(report.contains(operation), "{report}");
        }
    }

    #[test]
    fn unwinding_restores_terminal_and_propagates_panic() {
        let mut output = Vec::new();
        let mut restored = false;
        let result = catch_unwind(AssertUnwindSafe(|| {
            with_raw_terminal(
                &mut output,
                || {
                    restored = true;
                    Ok(())
                },
                || panic!("render failed"),
            )
        }));
        assert!(result.is_err());
        assert!(restored);
        assert_eq!(output, SESSION);
    }
}
