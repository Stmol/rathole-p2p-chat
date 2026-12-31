//! App-owned home-relay health for the chat endpoint.
//!
//! Iroh exposes relay connectivity only through its own watcher
//! ([`Endpoint::home_relay_status`]). This module converts that Iroh value into an
//! app-owned, `Eq` value and republishes transitions through a
//! `tokio::sync::watch` channel, so no session actor holds an Iroh watcher and
//! the endpoint's relay flaps appear in the JSONL log instead of only in the Iroh
//! trace file.
//!
//! Relay health is observation only: this module never touches a connection. In
//! the observed environment the home relay flaps every 7-15 s, so retiring or
//! re-dialing a connection on every relay transition would churn connections
//! while carrying no evidence that the selected path is broken. Recovery is
//! driven by path and delivery evidence
//! ([`super::session`]), and relay health is recorded as a diagnostic on it.

use iroh::{Endpoint, Watcher, endpoint::RelayStatus};
use tokio::{sync::watch, task::JoinHandle};

use crate::logging::{self, LogFields};

/// App-owned connection health of the endpoint's configured home relays.
///
/// The transport logs each transition once. Sessions need only the cumulative
/// observation in [`RelayHistory`], never an Iroh watcher or an error string.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RelayHealth {
    /// The bound endpoint configures no relay transports.
    ///
    /// This is local configuration, not a failure: a direct-only endpoint is
    /// never reported as unhealthy.
    Disabled,
    /// Every configured home relay reports a live connection.
    Connected,
    /// At least one configured home relay is not connected.
    Disconnected {
        /// Most recent relay connection error observed in the report.
        ///
        /// Free-form Iroh diagnostic text; it is displayed and logged, never
        /// parsed and never matched on.
        last_error: Option<String>,
    },
}

impl RelayHealth {
    /// Stable label used by the state-change diagnostic.
    pub(super) fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Connected => "connected",
            Self::Disconnected { .. } => "disconnected",
        }
    }
}

/// A snapshot at connection attach remains valid across coalesced watch updates.
/// The count advances once per observed outage, even when its error text changes.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RelayHistory {
    outages: u64,
    disconnected: bool,
}

impl RelayHistory {
    fn observe(&mut self, value: &RelayHealth) {
        let disconnected = matches!(value, RelayHealth::Disconnected { .. });
        if disconnected && !self.disconnected {
            self.outages = self
                .outages
                .checked_add(1)
                .expect("relay outage count exhausted");
        }
        self.disconnected = disconnected;
    }

    /// Includes an outage already in progress when the connection attached.
    pub(super) fn unhealthy_since(self, attached: Self) -> bool {
        attached.disconnected || self.outages != attached.outages
    }
}

/// One observation about a single configured home relay.
///
/// The value is app-owned so the folding rule is testable without an endpoint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RelayReport {
    /// Whether the endpoint currently holds a connection to this relay.
    pub(super) connected: bool,
    /// Most recent connection error, when this relay reported one.
    pub(super) last_error: Option<String>,
}

/// Folds home-relay observations into one app-owned health value.
///
/// An empty report means the endpoint has no relay transports, so the result is
/// [`RelayHealth::Disabled`] and never unhealthy. Otherwise any relay that is not
/// connected makes the result `Disconnected`; the last non-empty error in the
/// report supplies `last_error`, and an entry that is disconnected without a
/// recorded error does not erase an error an earlier entry already reported. The
/// value is rebuilt from the live relay map on every update, so every entry
/// describes the current state of one relay and the tie-break only decides which
/// of several simultaneous failures is displayed.
#[must_use]
pub(super) fn relay_health(reports: &[RelayReport]) -> RelayHealth {
    if reports.is_empty() {
        return RelayHealth::Disabled;
    }
    let mut disconnected = false;
    let mut last_error = None;
    for report in reports {
        if !report.connected {
            disconnected = true;
            if report.last_error.is_some() {
                last_error = report.last_error.clone();
            }
        }
    }
    if disconnected {
        RelayHealth::Disconnected { last_error }
    } else {
        RelayHealth::Connected
    }
}

/// Decides what one home-relay report publishes, if anything.
///
/// Iroh reports nothing at all until it has selected a home relay, which happens
/// seconds after the endpoint binds, so an empty report is only "no relay
/// transports" when the transport itself has no relays configured. Republishing
/// the empty report as [`RelayHealth::Disabled`] would both misstate a
/// relay-capable endpoint and end the watch before it ever saw a relay.
///
/// Returns `None` when there is nothing to publish yet.
#[must_use]
pub(super) fn health_from_report(
    relays_configured: bool,
    reports: &[RelayReport],
) -> Option<RelayHealth> {
    if !relays_configured {
        return Some(RelayHealth::Disabled);
    }
    if reports.is_empty() {
        return None;
    }
    Some(relay_health(reports))
}

/// Converts Iroh's home-relay status list into app-owned reports.
///
/// This is the only place that reads Iroh relay types, so no session, domain, or
/// TUI value depends on them. The error string is Iroh's display form for a
/// private failure chain; it carries no secret material and is meant to be
/// logged.
#[must_use]
pub(super) fn reports_from_statuses(statuses: &[RelayStatus]) -> Vec<RelayReport> {
    statuses
        .iter()
        .map(|status| RelayReport {
            connected: status.is_connected(),
            last_error: status.last_error().map(|error| error.to_string()),
        })
        .collect()
}

/// Watches the endpoint's home-relay status and republishes app-owned health.
///
/// Exactly one task runs per bound endpoint for the endpoint's lifetime. It
/// publishes one value per observed health transition and logs each published
/// transition once as `relay_health_changed` with the state, the number of
/// reporting home relays, and any error text. Reports that carry no relay yet are
/// skipped rather than published (see [`health_from_report`]). The task returns
/// immediately for an endpoint without relay transports, because Iroh fixes the
/// relay transport set at bind time and a `disabled` value can never change, and
/// otherwise ends when Iroh's watcher disconnects (the endpoint or its relay
/// transports were dropped). The caller owns the returned handle and aborts it on
/// shutdown.
pub(super) fn spawn_watcher(
    endpoint: Endpoint,
    relays_configured: bool,
    health: watch::Sender<RelayHistory>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut statuses = endpoint.home_relay_status();
        let mut current = None;
        let mut snapshot = statuses.get();
        loop {
            let reports = reports_from_statuses(&snapshot);
            if let Some(next) = health_from_report(relays_configured, &reports)
                && Some(&next) != current.as_ref()
            {
                publish(&health, &next, reports.len());
                if next == RelayHealth::Disabled {
                    return;
                }
                current = Some(next);
            }
            snapshot = match statuses.updated().await {
                Ok(snapshot) => snapshot,
                Err(disconnected) => {
                    logging::log_warn(
                        "transport",
                        "relay_health_watch_stopped",
                        LogFields::default().error(disconnected),
                    );
                    return;
                }
            };
        }
    })
}

/// Publishes one health value and records the transition exactly once.
///
/// Update the history before logging so a concurrent stall can already see it.
/// `send_modify` preserves the history even when no session is subscribed.
fn publish(health: &watch::Sender<RelayHistory>, value: &RelayHealth, relay_count: usize) {
    health.send_modify(|history| history.observe(value));
    let mut fields = LogFields::default()
        .status(value.as_str())
        .detail("relay_count", relay_count.to_string());
    if let RelayHealth::Disconnected { last_error } = value
        && let Some(error) = last_error
    {
        fields = fields.detail("last_error", error.clone());
    }
    logging::log_event("transport", "relay_health_changed", fields);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesced_outage_belongs_only_to_connections_that_overlapped_it() {
        let (health, session) = watch::channel(RelayHistory::default());
        publish(&health, &RelayHealth::Connected, 1);
        let original = *session.borrow();
        publish(&health, &RelayHealth::Disconnected { last_error: None }, 1);
        let during = *health.borrow();
        publish(
            &health,
            &RelayHealth::Disconnected {
                last_error: Some("timeout".into()),
            },
            1,
        );
        publish(&health, &RelayHealth::Connected, 1);
        let recovered = *session.borrow();
        assert_eq!(recovered.outages, 1);
        assert!(recovered.unhealthy_since(original));
        assert!(recovered.unhealthy_since(during));
        assert!(!recovered.unhealthy_since(recovered));
        publish(&health, &RelayHealth::Disconnected { last_error: None }, 1);
        assert!(session.borrow().unhealthy_since(recovered));
    }

    fn connected() -> RelayReport {
        RelayReport {
            connected: true,
            last_error: None,
        }
    }

    fn disconnected(last_error: Option<&str>) -> RelayReport {
        RelayReport {
            connected: false,
            last_error: last_error.map(str::to_owned),
        }
    }

    /// A mode without relays must never be reported as unhealthy, and a complete
    /// set of healthy relays is the healthy value.
    #[test]
    fn folding_distinguishes_disabled_connected_and_disconnected() {
        assert_eq!(relay_health(&[]), RelayHealth::Disabled);
        assert_eq!(
            relay_health(&[connected(), connected()]),
            RelayHealth::Connected
        );
        assert_eq!(
            relay_health(&[connected(), disconnected(Some("ping timeout"))]),
            RelayHealth::Disconnected {
                last_error: Some("ping timeout".to_owned()),
            }
        );
        assert_eq!(
            relay_health(&[disconnected(None)]),
            RelayHealth::Disconnected { last_error: None }
        );
    }

    /// A relay-capable endpoint must not publish a state before Iroh has selected
    /// a home relay, and a direct-only endpoint must publish `disabled` exactly
    /// once instead of waiting forever.
    #[test]
    fn empty_reports_only_mean_disabled_without_relay_transports() {
        assert_eq!(health_from_report(false, &[]), Some(RelayHealth::Disabled));
        assert_eq!(health_from_report(true, &[]), None);
        assert_eq!(
            health_from_report(true, &[connected()]),
            Some(RelayHealth::Connected)
        );
        assert_eq!(
            health_from_report(true, &[disconnected(Some("ping timeout"))]),
            Some(RelayHealth::Disconnected {
                last_error: Some("ping timeout".to_owned()),
            })
        );
        // A home-relay switch can leave the report empty for a moment; that is
        // still not a relay-less endpoint.
        assert_eq!(health_from_report(true, &[]), None);
    }

    /// The most recent reported failure must survive entries that carry no error,
    /// and any later healthy report must return the value to `Connected`.
    #[test]
    fn folding_keeps_the_last_error_and_recovers() {
        assert_eq!(
            relay_health(&[
                disconnected(Some("ping timeout")),
                disconnected(None),
                connected()
            ]),
            RelayHealth::Disconnected {
                last_error: Some("ping timeout".to_owned()),
            }
        );
        assert_eq!(
            relay_health(&[disconnected(Some("relay refused")), connected()]),
            RelayHealth::Disconnected {
                last_error: Some("relay refused".to_owned()),
            }
        );
        assert_eq!(
            relay_health(&[connected(), connected()]),
            RelayHealth::Connected
        );
        // Every state has a distinct log label.
        assert_eq!(RelayHealth::Disabled.as_str(), "disabled");
        assert_eq!(RelayHealth::Connected.as_str(), "connected");
        assert_eq!(
            RelayHealth::Disconnected { last_error: None }.as_str(),
            "disconnected"
        );
    }
}
