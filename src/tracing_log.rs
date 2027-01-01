//! Iroh's internal `tracing` diagnostics, captured into their own file.
//!
//! The application JSONL log in [`crate::logging`] records Rathole's own events
//! under a versioned schema. Iroh writes a second, unrelated stream: path
//! lifecycle, QUIC NAT-traversal rounds, connection setup, relay status, and
//! relay throttling notices. Those records are the only way to explain why the
//! transport kept or changed a path, so they are written here rather than
//! discarded, and they are written to a **separate** file because the JSONL
//! schema is a contract that other tooling parses.
//!
//! Lifecycle: [`init`] runs once per process, immediately after the JSONL logger
//! is initialized and before the Iroh endpoint is bound, so no transport event
//! is lost. The subscriber is installed globally and owns the file for the rest
//! of the process; there is no guard value to keep alive and no shutdown call.
//!
//! Failure behavior: a missing or already existing trace file, an unusable
//! filter, or an already installed subscriber is a hard startup error. A trace
//! that cannot be written is a diagnostic fault the operator has to see, not a
//! condition to paper over. Per-record write errors are the one exception: the
//! layer reports them to its own writer and never panics, because diagnostics
//! must not become a new failure mode for the chat runtime.
//!
//! Privacy: JSON formatting includes parent spans. Filter URL-bearing fields
//! after span expansion, before any part of the record reaches disk.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use tracing_subscriber::{Layer, filter::Targets, fmt, layer::SubscriberExt};

/// Environment variable that overrides the captured targets and levels.
pub(crate) const TRACE_FILTER_ENV: &str = "RATHOLE_TRACE_FILTER";

/// Targets captured when [`TRACE_FILTER_ENV`] is unset.
///
/// `iroh::_events` carries the structured transition events (path open/select/
/// abandon, QNT rounds, connection and relay changes) at debug level. The
/// broader `iroh` filter keeps relay warnings — including the rate-limiting
/// notice — which are logged outside the `_events` namespace. `noq` warnings
/// carry the QUIC-level errors that explain a stalled path.
const DEFAULT_TRACE_FILTER: &str = "iroh::_events=debug,iroh=info,iroh_relay=warn,noq=warn";

/// Extension appended to the application log file name for the trace file.
const TRACE_FILE_EXTENSION: &str = "trace.log";

/// Creates the process trace file and installs the capturing subscriber.
///
/// Returns the trace file path so the caller can report it next to the JSONL
/// log path. Must be called at most once per process and before any Iroh
/// endpoint is bound.
pub(crate) fn init(app_log_path: &Path) -> io::Result<PathBuf> {
    let filter = configured_filter(env::var(TRACE_FILTER_ENV))?;
    let path = trace_path_for(app_log_path);
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    tracing::subscriber::set_global_default(subscriber(file, filter))
        .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(path)
}

/// Returns the trace file path that belongs to one application log file.
///
/// The trace is a sibling of the JSONL log with the same stem, so a paired run
/// identifies both files from the single documented `RATHOLE_LOG_FILE` value.
fn trace_path_for(app_log_path: &Path) -> PathBuf {
    app_log_path.with_extension(TRACE_FILE_EXTENSION)
}

/// Resolves the capture filter from an optional configured value.
///
/// A configured value that does not parse is an error naming the value, not a
/// silent fallback to the built-in filter: admitting it would report one filter
/// and capture another.
fn configured_filter(value: Result<String, env::VarError>) -> io::Result<Targets> {
    match value {
        Ok(filter) => trace_filter(Some(&filter)),
        Err(env::VarError::NotPresent) => trace_filter(None),
        Err(env::VarError::NotUnicode(_)) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{TRACE_FILTER_ENV} must be valid Unicode"),
        )),
    }
}

fn trace_filter(configured: Option<&str>) -> io::Result<Targets> {
    match configured {
        Some(value) => value.parse::<Targets>().map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{TRACE_FILTER_ENV}={value:?} is not a valid target filter: {error}"),
            )
        }),
        None => DEFAULT_TRACE_FILTER.parse::<Targets>().map_err(|error| {
            io::Error::other(format!(
                "the built-in trace filter {DEFAULT_TRACE_FILTER:?} is invalid: {error}"
            ))
        }),
    }
}

/// Builds the subscriber that writes `filter`-selected events to `file`.
///
/// Records are one JSON object per line, matching the shape of the application
/// JSONL log so both files can be filtered and joined with the same tooling.
fn subscriber(file: fs::File, filter: Targets) -> impl tracing::Subscriber + Send + Sync {
    let writer = TraceWriter {
        file: Arc::new(Mutex::new(file)),
    };
    tracing_subscriber::registry().with(
        fmt::layer()
            .json()
            .with_ansi(false)
            .with_target(true)
            .with_level(true)
            .event_format(SafeJson)
            .with_writer(writer)
            .with_filter(filter),
    )
}

struct SafeJson;

impl<S, N> fmt::FormatEvent<S, N> for SafeJson
where
    S: tracing::Subscriber + for<'s> tracing_subscriber::registry::LookupSpan<'s>,
    N: for<'a> fmt::FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        context: &fmt::FmtContext<'_, S, N>,
        mut writer: fmt::format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        use serde_json::Value;
        fn scrub(value: &mut Value) {
            match value {
                Value::Array(values) => values.iter_mut().for_each(scrub),
                Value::Object(fields) => fields.values_mut().for_each(scrub),
                Value::String(text) if text.contains("://") => {
                    *text = crate::logging::safe_diagnostic(std::mem::take(text));
                }
                Value::String(text) if text.contains('/') => *text = "[path redacted]".into(),
                _ => {}
            }
        }
        let mut line = String::new();
        fmt::format()
            .json()
            .format_event(context, fmt::format::Writer::new(&mut line), event)?;
        if !line.contains('/') {
            return writer.write_str(&line);
        }
        let mut record: Value = serde_json::from_str(&line).map_err(|_| std::fmt::Error)?;
        scrub(&mut record);
        writeln!(writer, "{record}")
    }
}

/// Writer factory handing each event the shared trace file.
#[derive(Clone)]
struct TraceWriter {
    file: Arc<Mutex<fs::File>>,
}

/// Exclusive handle to the trace file for one formatted record.
struct TraceWriterGuard<'a> {
    file: MutexGuard<'a, fs::File>,
}

impl io::Write for TraceWriterGuard<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.file.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl<'a> fmt::MakeWriter<'a> for TraceWriter {
    type Writer = TraceWriterGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        // A poisoned lock means another thread panicked while writing a record.
        // The trace is best-effort, so the file is recovered rather than
        // propagated: losing diagnostics must not lose the chat session.
        TraceWriterGuard {
            file: self
                .file
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_trace(path: &Path) -> String {
        fs::read_to_string(path).expect("the trace file should be readable")
    }

    #[test]
    fn trace_path_is_a_sibling_of_the_application_log() {
        assert_eq!(
            trace_path_for(Path::new("/tmp/rathole-abc.jsonl")),
            PathBuf::from("/tmp/rathole-abc.trace.log")
        );
        assert_eq!(
            trace_path_for(Path::new("rathole-abc.jsonl")),
            PathBuf::from("rathole-abc.trace.log")
        );
    }

    #[test]
    fn invalid_encoding_is_distinct_from_an_absent_filter() {
        configured_filter(Err(env::VarError::NotPresent)).unwrap();
        let error =
            configured_filter(Err(env::VarError::NotUnicode("private".into()))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            error.to_string(),
            format!("{TRACE_FILTER_ENV} must be valid Unicode")
        );
    }

    #[test]
    fn the_built_in_filter_parses() {
        let filter = trace_filter(None).expect("the built-in filter must be valid");
        assert!(filter.to_string().contains("iroh::_events"));
    }

    #[test]
    fn a_configured_filter_replaces_the_built_in_one() {
        let filter = trace_filter(Some("noq=trace")).expect("a valid filter must be accepted");
        assert_eq!(filter.to_string(), "noq=trace");
    }

    #[test]
    fn an_invalid_configured_filter_names_the_value() {
        let error = trace_filter(Some("not a filter = =")).expect_err("must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(
            error.to_string().contains("not a filter = ="),
            "the error must name the rejected value: {error}"
        );
    }

    #[test]
    fn relay_routes_never_reach_nested_trace_records() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("relay.trace.log");
        let subscriber = subscriber(
            fs::File::create(&path).unwrap(),
            trace_filter(Some("trace")).unwrap(),
        );
        tracing::subscriber::with_default(subscriber, || {
            let url =
                crate::network::chat::parse_public_relay_url("https://relay.test/route-marker")
                    .unwrap();
            let _span = tracing::info_span!("relay", ?url).entered();
            tracing::info!(path = url.path(), "connected to {url}");
        });
        let captured = read_trace(&path);
        assert!(captured.contains("https://relay.test"));
        assert!(!captured.contains("route-marker"));
        for line in captured.lines() {
            serde_json::from_str::<serde_json::Value>(line).unwrap();
        }
    }

    #[test]
    fn captured_events_exclude_unselected_targets() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        let path = directory.path().join("run.trace.log");
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .expect("the trace file should be created");
        let filter = trace_filter(None).expect("the built-in filter must be valid");

        tracing::subscriber::with_default(subscriber(file, filter), || {
            tracing::debug!(target: "iroh::_events::qnt::init", remote = "peer", "qnt round");
            tracing::debug!(target: "noq::internal", "unselected target");
        });

        let captured = read_trace(&path);
        assert!(
            captured.contains("iroh::_events::qnt::init"),
            "selected targets must be captured: {captured}"
        );
        assert!(
            !captured.contains("unselected target"),
            "unselected targets must not be captured: {captured}"
        );
    }
}
