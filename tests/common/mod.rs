use rathole::storage::sqlite::{Repository, Snapshot};
use tempfile::TempDir;

/// Verify each command's durable output through a fresh connection.
pub fn snapshot(home: &TempDir) -> Snapshot {
    Repository::open(&home.path().join(".config/rathole/rathole.db"))
        .unwrap()
        .load()
        .unwrap()
}
