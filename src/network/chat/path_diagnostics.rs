//! Conversion from Iroh selected-path snapshots into app-neutral diagnostics.
//!
//! The network adapter owns this boundary so domain and TUI data never hold
//! Iroh `TransportAddr` or `Connection` values. Callers re-read
//! [`Connection::paths`] after path events, including `Lagged`, rather than
//! trusting a single event payload.

use iroh::endpoint::{Path, PathEvent, PathId};
use iroh::{TransportAddr, endpoint::Connection};

use crate::domain::connection::{SelectedPath, SelectedPathKind};

/// Runtime-only metadata extracted from one Iroh [`PathEvent`].
///
/// Used for JSONL correlation during path transitions. Message bodies and
/// secrets are never included.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PathEventDetails {
    /// Stable event-kind label used in JSONL records.
    pub kind: &'static str,
    /// Iroh path ID, when the event carries one.
    pub path_id: Option<String>,
    /// App-neutral selected-path classification, when available.
    pub path_kind: Option<&'static str>,
    /// Display form of the remote transport address, when available.
    pub path_remote: Option<String>,
    /// Number of events missed by a lagged subscription.
    pub missed: Option<u64>,
}

/// Returns a stable label and optional path fields for diagnostic logging.
///
/// Event payloads are treated as hints only; callers still re-read
/// [`Connection::paths`] before publishing selected-path diagnostics.
pub(super) fn path_event_details(event: &PathEvent) -> PathEventDetails {
    match event {
        PathEvent::Opened {
            id, remote_addr, ..
        }
        | PathEvent::Closed {
            id, remote_addr, ..
        }
        | PathEvent::Selected {
            id, remote_addr, ..
        } => {
            let selected = selected_path_from_transport_addr(remote_addr);
            PathEventDetails {
                kind: path_event_kind(event),
                path_id: Some(id.to_string()),
                path_kind: Some(selected.kind.as_str()),
                path_remote: selected.remote_address,
                missed: None,
            }
        }
        PathEvent::Lagged { missed, .. } => PathEventDetails {
            kind: "lagged",
            path_id: None,
            path_kind: None,
            path_remote: None,
            missed: Some(*missed),
        },
        _ => PathEventDetails {
            kind: path_event_kind(event),
            path_id: None,
            path_kind: None,
            path_remote: None,
            missed: None,
        },
    }
}

/// Stable JSONL label for an Iroh path lifecycle event.
pub(super) fn path_event_kind(event: &PathEvent) -> &'static str {
    match event {
        PathEvent::Opened { .. } => "opened",
        PathEvent::Closed { .. } => "closed",
        PathEvent::Selected { .. } => "selected",
        PathEvent::Lagged { .. } => "lagged",
        _ => "unknown",
    }
}

/// Reports whether any path of `connection` currently owns the peer's selection.
///
/// Iroh can apply the same route to several connections. Each snapshot
/// describes only this connection, which can stay open without a selection.
pub(super) fn connection_has_selected_path(connection: &Connection) -> bool {
    connection.paths().iter().any(|path| path.is_selected())
}

/// Transport counters read from one path.
///
/// Owned values rather than the borrowed Iroh snapshot, because a session stores
/// a baseline across health ticks and the borrowed path cannot cross an await.
/// The counters are cumulative for the path's lifetime, so a caller detects
/// progress by the growth of two samples, never by their absolute value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct SelectedPathCounters {
    /// Path identity, scoped to this connection.
    pub(super) path_id: PathId,
    /// Current round-trip time estimate.
    pub(super) rtt: std::time::Duration,
    /// Bytes sent on this path.
    pub(super) tx_bytes: u64,
    /// Datagrams sent on this path.
    pub(super) tx_datagrams: u64,
    /// Bytes received on this path.
    pub(super) rx_bytes: u64,
    /// Datagrams received on this path.
    pub(super) rx_datagrams: u64,
    /// Packets lost on this path.
    pub(super) lost_packets: u64,
}

/// Reads the transport counters of the connection's selected path.
///
/// Returns `None` when the connection owns no selected path: there is then no
/// path evidence to judge, and callers must not substitute another path's
/// counters.
#[must_use]
pub(super) fn selected_path_counters(connection: &Connection) -> Option<SelectedPathCounters> {
    let paths = connection.paths();
    let path = paths.iter().find(|path| path.is_selected())?;
    Some(path_counters(&path))
}

/// Reads one path's transport counters.
///
/// The single mapping from Iroh's path statistics to app-owned counters; the
/// connection snapshot log and the stall detector both read counters through it,
/// so a field rename cannot desynchronize them.
#[must_use]
pub(super) fn path_counters(path: &Path<'_>) -> SelectedPathCounters {
    let stats = path.stats();
    SelectedPathCounters {
        path_id: path.id(),
        rtt: stats.rtt,
        tx_bytes: stats.udp_tx.bytes,
        tx_datagrams: stats.udp_tx.datagrams,
        rx_bytes: stats.udp_rx.bytes,
        rx_datagrams: stats.udp_rx.datagrams,
        lost_packets: stats.lost_packets,
    }
}

/// Reads the currently selected path from an Iroh connection snapshot.
///
/// When no path is selected, returns [`SelectedPath::unknown`]. Relay
/// diagnostics contain only the origin, never an operator's route.
pub(super) fn selected_path_from_connection(connection: &Connection) -> SelectedPath {
    match connection.paths().iter().find(|path| path.is_selected()) {
        Some(path) => selected_path_from_transport_addr(path.remote_addr()),
        None => SelectedPath::unknown(),
    }
}

/// Converts a remote [`TransportAddr`] into an app-neutral selected-path value.
///
/// Unrecognised future address kinds map to [`SelectedPathKind::Unknown`]
/// without inventing a different classification.
pub(super) fn selected_path_from_transport_addr(addr: &TransportAddr) -> SelectedPath {
    match addr {
        TransportAddr::Ip(_) => {
            SelectedPath::new(SelectedPathKind::DirectIp, Some(addr.to_string()))
        }
        TransportAddr::Relay(url) => SelectedPath::new(
            SelectedPathKind::Relay,
            Some(format!("relay:{}", url.origin().ascii_serialization())),
        ),
        TransportAddr::Custom(_) => {
            SelectedPath::new(SelectedPathKind::Custom, Some(addr.to_string()))
        }
        _ => SelectedPath::unknown(),
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use iroh::RelayUrl;

    use super::*;

    #[test]
    fn converts_ip_transport_addr_to_direct_ip() {
        let addr = TransportAddr::Ip(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)),
            44321,
        ));
        let path = selected_path_from_transport_addr(&addr);
        assert_eq!(path.kind, SelectedPathKind::DirectIp);
        assert_eq!(path.remote_address.as_deref(), Some("ip:192.0.2.10:44321"));
    }

    #[test]
    fn converts_relay_transport_addr_to_relay() {
        let url: RelayUrl = "https://relay.example.test./private/route"
            .parse()
            .expect("relay url");
        let addr = TransportAddr::Relay(url);
        let path = selected_path_from_transport_addr(&addr);
        assert_eq!(path.kind, SelectedPathKind::Relay);
        let remote = path.remote_address.expect("relay address");
        assert_eq!(remote, "relay:https://relay.example.test.");
    }
}
