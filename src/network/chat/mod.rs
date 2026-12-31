//! Chat transport facade: protocol limits, transport policy, and the public
//! client/handle types used by the application layer.
//!
//! The module owns one Iroh endpoint per process and one peer session per
//! grant. Transport set and relay selection are fixed by Iroh at bind time, so
//! a policy change rebuilds the endpoint with the same device secret; that keeps
//! the peer ID and stored contacts valid while dropping live connections, which
//! each session then re-establishes through its recovery schedule.
//!
//! Wire-protocol concerns live in `crate::protocol`; this module may not add
//! fields to a frame, and never re-sends a message whose delivery outcome is
//! unknown, because the v1 protocol has no receiver-side deduplication.

mod delivery;
mod framing;
mod iroh_stream;
mod path_diagnostics;
mod relay_health;
mod session;
mod transport;

#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use iroh::EndpointId;
use rand::RngExt;
use thiserror::Error;
use tokio::{
    sync::{Mutex, Notify, RwLock, oneshot},
    task::JoinHandle,
};

use crate::domain::{connection::ContactConnectionState, contact::Grant, identity::PeerId};
use crate::network::identity::peer_id_to_endpoint_id;
use crate::protocol::{MessageId, RejectionCode, ValidationError};

use transport::TransportInner;

/// Converts configured relay servers into the relay URLs Iroh accepts.
///
/// Unusable URLs are an error rather than a skipped entry: silently dropping a
/// relay would change which servers the endpoint contacts.
pub use transport::relay_urls_from_servers;

/// Relay configuration is public. Validate before conversion because Iroh
/// can trace the URL while adding a trailing slash to the path.
pub(crate) fn parse_public_relay_url(input: &str) -> Result<iroh::RelayUrl, String> {
    validate_relay_url(input).map(iroh::RelayUrl::from)
}

/// Draft validation must not invoke transport tracing.
pub(crate) fn validate_relay_url(input: &str) -> Result<url::Url, String> {
    if input
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err("relay URL contains whitespace or control characters".into());
    }
    let url = url::Url::parse(input).map_err(|error| error.to_string())?;
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") || url.host().is_none() {
        return Err("relay URL requires an HTTP(S) or WebSocket host".into());
    }
    // URL normalization erases empty userinfo, including after extra slashes.
    let authority = input
        .split_once(':')
        .expect("parsed URL has a scheme")
        .1
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .expect("split always yields the first segment");
    if authority.contains('@') || url.query().is_some() || url.fragment().is_some() {
        return Err("public relay URLs cannot contain credentials, a query or a fragment".into());
    }
    Ok(url)
}

/// ALPN identifier for the v1 chat protocol.
pub const CHAT_ALPN: &[u8] = b"rathole/chat/1";
/// Capacity of the queue carrying accepted inbound messages to the session.
pub const INCOMING_QUEUE_CAPACITY: usize = 64;
/// Capacity of the queue carrying admitted outbound messages to their streams.
pub const OUTGOING_QUEUE_CAPACITY: usize = 64;
/// Maximum number of concurrent inbound peer sessions.
///
/// A permit is held for the lifetime of the session, so this bounds how many
/// remote peers can occupy the endpoint at once.
pub const MAX_INBOUND_SESSIONS: usize = 64;
/// Maximum number of concurrently handled inbound streams.
pub const MAX_INBOUND_STREAM_HANDLERS: usize = 64;
#[doc(hidden)]
pub const MAX_INBOUND_HANDLERS: usize = MAX_INBOUND_SESSIONS;
/// Maximum number of outbound dials allowed to be in flight at once.
pub const MAX_OUTBOUND_DIALS: usize = 8;
/// Maximum number of retained non-preferred connections per contact session.
///
/// Iroh needs only one client-side connection to start a NAT-traversal round, so
/// one retained candidate is enough; a larger number would only spend sockets and
/// handshake budget on the same peer.
pub const MAX_STANDBY_CONNECTIONS_PER_PEER: usize = 1;
/// Budget for handling one inbound message stream end to end.
pub const INBOUND_STREAM_TIMEOUT: Duration = Duration::from_secs(5);
/// Environment variable that selects the startup transport mode.
pub const PATH_MODE_ENV: &str = "RATHOLE_IROH_PATH_MODE";

#[cfg(not(test))]
pub const DELIVERY_TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(test)]
pub const DELIVERY_TIMEOUT: Duration = Duration::from_millis(500);

/// Per-attempt budget for one outbound contact dial.
///
/// The budget covers acquiring an outbound-dial permit and completing the Iroh
/// handshake. It deliberately does not cover relay readiness, which is awaited
/// separately and bounded by
/// [`DialRetryPolicy::transport_ready_timeout`].
///
/// The production value is larger than the first alpha value of five seconds
/// because a single attempt can legitimately need to resolve the peer through
/// the address lookup service (Iroh bounds a DNS query at three seconds), wait
/// for a relay connection attempt to fail over to the next candidate, and only
/// then complete the QUIC handshake.
#[cfg(not(test))]
pub const CONNECTION_DIAL_TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(test)]
pub const CONNECTION_DIAL_TIMEOUT: Duration = Duration::from_millis(100);

/// Per-attempt budget for one outbound contact dial whose transport plan may use
/// a relay.
///
/// Two budgets exist because the handshake cost differs by transport. A relay
/// dial must first establish the relay connection that carries the handshake:
/// observed acceptance runs completed such handshakes in six to ten seconds at
/// 120-770 ms round-trip time, and a relay that has just flapped adds the time
/// its client needs to reconnect. A direct dial has no such bootstrap step, so
/// keeping its short budget makes a wrong or stale address cheap to abandon.
///
/// The invariant both budgets serve: the local timeout must not abort a handshake
/// that is completing. Aborting one is visible on the other peer as
/// `aborted by peer: ... closed during the handshake`, which leaves the two peers
/// disagreeing about whether they are connected. The budget must therefore stay
/// above the slowest completing handshake of its transport, never below it.
///
/// Like [`CONNECTION_DIAL_TIMEOUT`] this covers acquiring an outbound-dial permit
/// and completing the handshake, but not relay readiness, which is awaited
/// separately and bounded by [`DialRetryPolicy::transport_ready_timeout`].
#[cfg(not(test))]
pub const RELAY_CONNECTION_DIAL_TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(test)]
pub const RELAY_CONNECTION_DIAL_TIMEOUT: Duration = Duration::from_millis(200);

/// How long a delivery on the selected path may carry no acknowledged progress
/// before the path is treated as black-holed.
///
/// A relay path can stay `selected` and `Available` while carrying no data, so a
/// session that waits for `ConnectionClosed` or for the path to disappear waits
/// forever. The window must be well above a healthy path's round-trip time —
/// including a relay round trip measured in hundreds of milliseconds — and well
/// below [`DELIVERY_TIMEOUT`], so a genuinely stuck path is retired before the
/// delivery deadline expires and a slow but working path is never declared dead.
#[cfg(not(test))]
pub const PATH_STALL_AFTER: Duration = Duration::from_secs(10);

#[cfg(test)]
pub const PATH_STALL_AFTER: Duration = Duration::from_millis(200);

/// How long a session retains a non-preferred connection as a direct-path candidate.
///
/// Iroh begins QUIC NAT traversal only from the client side of a connection
/// (`not holepunching: no client connection`). When two peers dial each other at
/// the same time, the deterministic `is_preferred` rule keeps exactly one
/// connection, so the peer that loses that decision owns no client-side
/// connection and can never start a traversal round. Retaining the loser for a
/// bounded window lets both sides attempt the direct path.
///
/// The production value matches Iroh's own path-upgrade interval of sixty
/// seconds: Iroh re-attempts an upgrade on that cadence anyway, so holding longer
/// buys nothing and costs a second live connection per contact.
#[cfg(not(test))]
pub const STANDBY_CONNECTION_HOLD: Duration = Duration::from_secs(60);

#[cfg(test)]
pub const STANDBY_CONNECTION_HOLD: Duration = Duration::from_millis(100);

/// Minimum retention of a direct-path candidate. In single-transport modes
/// the same window lets a peer finish its first stream on the losing connection.
///
/// A direct-path snapshot can belong to a connection the transport has already
/// stopped using, and iroh begins a NAT-traversal round only from a client-side
/// connection. Releasing the candidate on the first such snapshot would discard
/// the only connection that can still attempt the traversal, so a candidate
/// younger than this window is never released early.
#[cfg(not(test))]
pub const CANDIDATE_GRACE: Duration = Duration::from_secs(10);

#[cfg(test)]
pub const CANDIDATE_GRACE: Duration = Duration::from_millis(100);

/// Period at which a session re-reads its connections' selected paths.
///
/// iroh emits a path event only on the connection that gains the selection, so a
/// connection that loses it publishes nothing. Re-reading the snapshots on a
/// fixed period is the only way to notice that the transport moved the data path.
#[cfg(not(test))]
pub const SESSION_HEALTH_TICK: Duration = Duration::from_secs(2);

#[cfg(test)]
pub const SESSION_HEALTH_TICK: Duration = Duration::from_millis(50);

/// A session without a selected route can still carry QUIC frames. Only
/// prolonged absence of both selection and primary receive progress triggers
/// this fallback while the transport has not yet reported a close.
#[cfg(not(test))]
pub const PRIMARY_PATH_LOST_AFTER: Duration = Duration::from_secs(15);

#[cfg(test)]
pub const PRIMARY_PATH_LOST_AFTER: Duration = Duration::from_millis(200);

/// Production schedule for re-establishing a contact session's transport.
///
/// The transport must recover on its own for as long as the contact remains in
/// the local allowlist, the application is running, and the selected transport
/// mode can reach the peer at all. This policy bounds that recovery: retries are
/// delayed, grow geometrically, and are capped so a permanently unreachable
/// contact cannot generate unbounded dial traffic.
///
/// The policy is part of [`ChatTransportConfig`] so tests can shorten every
/// delay without changing the production contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DialRetryPolicy {
    /// Delay before the first retry after a failed attempt.
    ///
    /// Each consecutive failure doubles the delay up to
    /// [`Self::max_backoff`]. The applied delay carries a small random jitter so
    /// two peers that lost the same connection do not dial in lockstep.
    pub initial_backoff: Duration,
    /// Upper bound for one scheduled retry delay.
    pub max_backoff: Duration,
    /// Delay before re-dialing after an established connection was lost.
    ///
    /// This is intentionally shorter than [`Self::initial_backoff`]: losing a
    /// working connection is usually a transient network event, whereas a failed
    /// dial may mean the peer is simply not running yet.
    pub reconnect_delay: Duration,
    /// Maximum time to wait for relay readiness before the first dial of a
    /// session.
    ///
    /// `Endpoint::bind` returns before Iroh has selected a relay, so a dial
    /// started immediately after binding competes with relay selection. Waiting
    /// (bounded) for at least one home relay removes that race. The wait is
    /// skipped entirely for transport modes without relays, and a timeout is
    /// mandatory because Iroh's readiness future never completes without a
    /// working WAN connection.
    pub transport_ready_timeout: Duration,
}

impl Default for DialRetryPolicy {
    fn default() -> Self {
        Self {
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(30),
            reconnect_delay: Duration::from_millis(500),
            transport_ready_timeout: Duration::from_secs(10),
        }
    }
}

/// Cheap, cloneable handle for application-side transport operations.
///
/// A clone shares the one endpoint and its peer sessions; it grants no
/// authority beyond the allowlist checks performed on every send.
#[derive(Clone)]
pub struct ChatClient {
    inner: Arc<TransportInner>,
}

/// Owner of the Iroh endpoint and its inbound accept task.
///
/// Exactly one instance exists per process. Dropping it does not stop the accept
/// task or the relay health watcher, so shutdown must go through
/// [`ChatTransport::shutdown`].
pub struct ChatTransport {
    inner: Arc<TransportInner>,
    accept_task: JoinHandle<()>,
    relay_health_task: JoinHandle<()>,
}

/// Configured transport mode for the chat endpoint.
///
/// This is a local policy input, not a report of the path Iroh actually
/// selected. Each mode maps to a concrete transport composition described by
/// [`TransportPlan`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IrohPathMode {
    /// Relays plus direct IP paths. Iroh picks the best usable path and falls
    /// back to the relay whenever a direct path is not available.
    Auto,
    /// Relays only. Direct IP transports are removed from the endpoint, which
    /// also makes hole punching impossible.
    RelayOnly,
    /// Direct IP paths only. Relays are disabled, so the endpoint cannot
    /// traverse a restrictive NAT and can only reach a peer whose address it can
    /// resolve locally or through the address lookup service.
    DirectOnly,
}

impl IrohPathMode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "relay-only" => Ok(Self::RelayOnly),
            "direct-only" => Ok(Self::DirectOnly),
            _ => Err(format!(
                "invalid {PATH_MODE_ENV} value; expected auto, relay-only, or direct-only"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::RelayOnly => "relay-only",
            Self::DirectOnly => "direct-only",
        }
    }

    /// Human-readable label for the contact details panel.
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (relay + direct)",
            Self::RelayOnly => "Relay only",
            Self::DirectOnly => "Direct only (LAN discovery)",
        }
    }

    /// Reports whether this mode configures relay transports at all.
    ///
    /// Used to decide whether waiting for relay readiness can ever succeed. A
    /// mode without relays can never satisfy that wait, so callers must skip it
    /// instead of burning a full timeout.
    pub fn uses_relay(self) -> bool {
        match self {
            Self::Auto | Self::RelayOnly => true,
            Self::DirectOnly => false,
        }
    }

    /// Returns the transport composition this mode requests.
    pub fn transport_plan(self) -> TransportPlan {
        match self {
            Self::Auto => TransportPlan {
                relay: true,
                direct_ip: true,
            },
            Self::RelayOnly => TransportPlan {
                relay: true,
                direct_ip: false,
            },
            Self::DirectOnly => TransportPlan {
                relay: false,
                direct_ip: true,
            },
        }
    }
}

/// Transport composition requested by an [`IrohPathMode`].
///
/// Kept as a separate value so the mode-to-transport mapping is testable without
/// binding a socket: Iroh's endpoint builder exposes no way to read back the
/// transport set it was given.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TransportPlan {
    /// Whether relay transports are configured.
    pub relay: bool,
    /// Whether direct IP transports are configured.
    ///
    /// Disabling these removes direct paths and hole punching together, because
    /// hole punching is performed over IP transports.
    pub direct_ip: bool,
}

/// Transport configuration for one chat session.
///
/// This value is owned by the transport for the lifetime of a bound endpoint
/// because Iroh fixes relay selection and the enabled transport set at bind
/// time. Applying a different configuration therefore requires rebinding the
/// endpoint, which keeps the same device secret and therefore the same
/// [`PeerId`] while dropping every live connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChatTransportConfig {
    /// Configured transport mode, not the observed selected path.
    pub path_mode: IrohPathMode,
    /// Per-attempt outbound dial budget for a transport plan without relays.
    pub dial_timeout: Duration,
    /// Per-attempt outbound dial budget for a transport plan that may use a
    /// relay.
    ///
    /// Chosen from the transport plan by the session's single dial-budget rule,
    /// never by a call site's own choice: a relay handshake needs its own, longer
    /// budget than a direct one.
    pub relay_dial_timeout: Duration,
    /// Maximum time a delivery on the selected path may show no acknowledged
    /// progress before the path is treated as black-holed.
    pub path_stall_after: Duration,
    /// Recovery schedule used while a contact session is not connected.
    pub retry: DialRetryPolicy,
    /// How long a non-preferred connection is retained as a direct-path
    /// candidate while the preferred connection is not already direct.
    pub standby_hold: Duration,
    /// Minimum retention of, and minimum age before early release of, a
    /// candidate while the primary reports a direct path.
    pub candidate_grace: Duration,
    /// Period at which a session re-reads selected paths for promotion and loss.
    pub session_health_tick: Duration,
    /// Maximum time without a selected route or primary receive progress.
    pub primary_path_lost_after: Duration,
}

impl Default for ChatTransportConfig {
    fn default() -> Self {
        Self {
            path_mode: IrohPathMode::Auto,
            dial_timeout: CONNECTION_DIAL_TIMEOUT,
            relay_dial_timeout: RELAY_CONNECTION_DIAL_TIMEOUT,
            path_stall_after: PATH_STALL_AFTER,
            retry: DialRetryPolicy::default(),
            standby_hold: STANDBY_CONNECTION_HOLD,
            candidate_grace: CANDIDATE_GRACE,
            session_health_tick: SESSION_HEALTH_TICK,
            primary_path_lost_after: PRIMARY_PATH_LOST_AFTER,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IncomingText {
    pub peer_id: PeerId,
    pub grant: Grant,
    pub message_id: MessageId,
    pub sent_at_unix_ms: i64,
    pub body: String,
}

/// Runtime connection update for a known contact.
///
/// Carries the coarse session state plus selected-path diagnostics, an optional
/// monotonic logical-session start time, and the current recovery diagnostics of
/// the session's outbound dial plan.
///
/// Path, duration, and recovery fields are runtime-only and must not introduce
/// Iroh types into application or TUI data, and must never be persisted. The
/// recovery fields describe this process's own dial scheduling; they are not
/// remote presence and not a promise that a future attempt will succeed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PeerConnectionEvent {
    /// Only current grants on the current transport may update live diagnostics.
    pub grant: Grant,
    pub peer_id: PeerId,
    /// Coarse externally visible session state.
    pub state: ContactConnectionState,
    /// Selected transport path at the time of publication.
    pub selected_path: crate::domain::connection::SelectedPath,
    /// Monotonic start of the current logical `Connected` period.
    pub connected_since: Option<std::time::Instant>,
    /// Number of consecutive failed outbound dials since the last connection.
    ///
    /// Zero while no attempt has failed, including while a dial is in flight.
    pub dial_failures: u32,
    /// Monotonic time of the next scheduled outbound dial, when one exists.
    ///
    /// `None` when a dial is currently in flight, when the session is connected,
    /// or when no further attempt is scheduled. Absolute rather than relative so
    /// a renderer can compute a live countdown without drift between publication
    /// and display.
    pub next_dial_at: Option<std::time::Instant>,
    /// Only static causes cross into UI diagnostics. The matching technical
    /// event retains the observed transport error and endpoint.
    pub last_dial_error: Option<&'static str>,
}

pub struct DeliveryHandle {
    pub peer_id: PeerId,
    pub grant: Grant,
    pub message_id: MessageId,
    pub sent_at_unix_ms: i64,
    completion: oneshot::Receiver<Result<DeliveryReceipt, DeliveryError>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeliveryReceipt {
    pub message_id: MessageId,
    pub received_at_unix_ms: i64,
}

/// Errors that prevent a chat transport from starting.
#[derive(Debug, Error)]
pub enum ChatStartError {
    #[error("stored contact is not a valid Iroh EndpointId: {0}")]
    InvalidContact(String),
    #[error("could not bind the Iroh chat endpoint: {0}")]
    Bind(String),
    #[error("chat transport cleanup failed: {0}")]
    Shutdown(String),
    #[error("invalid Iroh path mode: {0}")]
    InvalidPathMode(String),
    /// A relay URL could not be used by the transport.
    ///
    /// Reported instead of dropping the entry, because a dropped relay silently
    /// changes which servers the endpoint contacts.
    #[error("relay URL at index {index} is unusable: {reason}")]
    UnusableRelay { index: usize, reason: String },
    /// A relay-using transport mode was requested without an enabled relay.
    ///
    /// Reported instead of substituting another relay set, because the
    /// substitution would contradict the configuration the user set and the TUI
    /// displayed.
    #[error("transport mode {mode} requires at least one enabled relay, but none is configured")]
    NoEnabledRelay { mode: &'static str },
}

#[derive(Clone, Debug, Error)]
pub enum DeliveryError {
    #[error("peer is not a local contact")]
    NotAContact,
    #[error("peer connection is still being checked")]
    PeerConnectionPending,
    #[error("peer is not connected")]
    PeerNotConnected,
    #[error("message body is invalid: {0}")]
    Validation(#[from] ValidationError),
    #[error("delivery timed out after {DELIVERY_TIMEOUT:?}")]
    TimedOut,
    /// The peer's selected path stopped carrying data while this delivery was in
    /// flight, so the message outcome is unknown.
    ///
    /// Reported instead of waiting for the delivery deadline, and distinct from
    /// [`Self::TimedOut`]: the local write path was healthy and the peer's path
    /// was not.
    #[error("the peer's path stopped carrying data")]
    PathStalled,
    #[error("per-peer outgoing queue is full")]
    QueueFull,
    #[error("remote peer rejected the message: {0:?}")]
    Rejected(RejectionCode),
    #[error("chat peer violated the v1 request-response protocol")]
    ProtocolViolation,
    #[error("Iroh transport failed: {0}")]
    Transport(String),
    #[error("the chat transport has shut down")]
    ShutDown,
}

impl DeliveryHandle {
    pub async fn wait(self) -> Result<DeliveryReceipt, DeliveryError> {
        self.completion
            .await
            .unwrap_or(Err(DeliveryError::ShutDown))
    }
}

type Permissions = HashMap<EndpointId, Grant>;

pub(super) struct ContactAllowlist(RwLock<Arc<Permissions>>);

impl ContactAllowlist {
    fn parse(peers: impl IntoIterator<Item = (PeerId, Grant)>) -> Result<Permissions> {
        let mut permissions = Permissions::new();
        let mut ids = HashSet::new();
        for (peer, grant) in peers {
            let endpoint = peer_id_to_endpoint_id(&peer)?;
            anyhow::ensure!(
                permissions.insert(endpoint, grant).is_none(),
                "duplicate permission for {endpoint}"
            );
            anyhow::ensure!(ids.insert(grant.id), "duplicate grant {}", grant.id.get());
        }
        Ok(permissions)
    }

    fn new(peers: impl IntoIterator<Item = (PeerId, Grant)>) -> Result<Self> {
        Ok(Self(RwLock::new(Arc::new(Self::parse(peers)?))))
    }

    async fn snapshot(&self) -> Arc<Permissions> {
        self.0.read().await.clone()
    }

    /// Keep publication or dispatch within this guard, without awaiting I/O.
    async fn authorise(
        &self,
        peer: EndpointId,
        grant: Grant,
    ) -> Option<tokio::sync::RwLockReadGuard<'_, Arc<Permissions>>> {
        let current = self.0.read().await;
        (current.get(&peer) == Some(&grant)).then_some(current)
    }

    #[cfg(test)]
    async fn replace(&self, peers: impl IntoIterator<Item = (PeerId, Grant)>) -> Result<()> {
        self.edit(|| ((), peers)).await.map(|_| ())
    }

    /// The caller holds the session map through publication and detachment.
    async fn edit<T, P: IntoIterator<Item = (PeerId, Grant)>>(
        &self,
        decide: impl FnOnce() -> (T, P),
    ) -> Result<(T, Permissions, Vec<EndpointId>)> {
        let mut current = self.0.write().await;
        let (outcome, peers) = decide();
        let replacement = Self::parse(peers)?;
        let removed = current
            .iter()
            .filter_map(|(peer, grant)| (replacement.get(peer) != Some(grant)).then_some(*peer))
            .collect();
        let added = replacement
            .iter()
            .filter_map(|(peer, grant)| {
                (current.get(peer) != Some(grant)).then_some((*peer, *grant))
            })
            .collect();
        *current = Arc::new(replacement);
        Ok((outcome, added, removed))
    }
}

pub(super) fn random_message_id() -> MessageId {
    MessageId::new(rand::rng().random())
}

pub(super) fn unix_ms_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

pub(super) type CompletionSlot =
    Arc<Mutex<Option<oneshot::Sender<Result<DeliveryReceipt, DeliveryError>>>>>;

pub(super) async fn resolve_once(
    completion: &CompletionSlot,
    result: Result<DeliveryReceipt, DeliveryError>,
) {
    if let Some(sender) = completion.lock().await.take() {
        let _ = sender.send(result);
    }
}

pub(super) struct DeliveryCancellation {
    cancelled: std::sync::atomic::AtomicBool,
    notify: Notify,
}

impl DeliveryCancellation {
    pub(super) fn new() -> Self {
        Self {
            cancelled: std::sync::atomic::AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    pub(super) fn cancel(&self) -> bool {
        let won = !self
            .cancelled
            .swap(true, std::sync::atomic::Ordering::AcqRel);
        self.notify.notify_waiters();
        won
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) async fn wait(&self) {
        if self.is_cancelled() {
            return;
        }
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

#[cfg(test)]
mod allowlist_tests {
    use iroh::SecretKey;

    use super::*;
    use crate::network::identity::peer_id_to_endpoint_id;

    #[tokio::test]
    async fn edit_blocks_admission_until_permissions_are_published() {
        let valid = PeerId::from_canonical(SecretKey::generate().public().to_string());
        let allowlist = ContactAllowlist::new([(valid.clone(), tests::grant())]).unwrap();
        allowlist
            .edit(|| {
                assert!(allowlist.0.try_read().is_err());
                ((), [])
            })
            .await
            .unwrap();
        assert!(allowlist.snapshot().await.is_empty());
    }

    #[tokio::test]
    async fn failed_contact_replacement_keeps_the_previous_allowlist() {
        let valid = PeerId::from_canonical(SecretKey::from_bytes(&[32; 32]).public().to_string());
        let allowlist = ContactAllowlist::new([(valid.clone(), tests::grant())]).unwrap();
        assert!(
            allowlist
                .replace([(
                    PeerId::from_canonical("not-an-endpoint-id".to_owned()),
                    tests::grant()
                )])
                .await
                .is_err()
        );
        assert_eq!(
            allowlist
                .snapshot()
                .await
                .get(&peer_id_to_endpoint_id(&valid).unwrap()),
            Some(&tests::grant())
        );
    }
}

#[cfg(test)]
mod path_mode_tests {
    use super::*;

    #[test]
    fn path_mode_parser_accepts_every_documented_mode() {
        assert_eq!(IrohPathMode::parse("auto"), Ok(IrohPathMode::Auto));
        assert_eq!(
            IrohPathMode::parse("relay-only"),
            Ok(IrohPathMode::RelayOnly)
        );
        assert_eq!(
            IrohPathMode::parse("direct-only"),
            Ok(IrohPathMode::DirectOnly)
        );
        assert!(IrohPathMode::parse("direct").is_err());
        assert!(IrohPathMode::parse("").is_err());
    }

    /// Every mode must round-trip through its stable log label.
    #[test]
    fn path_mode_labels_round_trip_through_parse() {
        for mode in [
            IrohPathMode::Auto,
            IrohPathMode::RelayOnly,
            IrohPathMode::DirectOnly,
        ] {
            assert_eq!(IrohPathMode::parse(mode.as_str()), Ok(mode));
            assert!(!mode.display_label().is_empty());
        }
    }

    /// The mode-to-transport mapping must match the documented contract.
    #[test]
    fn transport_plans_match_the_documented_modes() {
        assert_eq!(
            IrohPathMode::Auto.transport_plan(),
            TransportPlan {
                relay: true,
                direct_ip: true
            }
        );
        assert_eq!(
            IrohPathMode::RelayOnly.transport_plan(),
            TransportPlan {
                relay: true,
                direct_ip: false
            }
        );
        assert_eq!(
            IrohPathMode::DirectOnly.transport_plan(),
            TransportPlan {
                relay: false,
                direct_ip: true
            }
        );
    }

    /// The shipped recovery schedule must stay bounded and ordered.
    #[test]
    fn default_retry_policy_is_bounded_and_ordered() {
        let policy = DialRetryPolicy::default();
        assert!(policy.initial_backoff > Duration::ZERO);
        assert!(policy.initial_backoff <= policy.max_backoff);
        assert!(policy.reconnect_delay <= policy.initial_backoff);
        assert!(policy.transport_ready_timeout > Duration::ZERO);
    }

    /// Timed NAT holds and loss checks use the shipped positive windows.
    #[test]
    fn default_transport_windows_are_the_shipped_constants() {
        let config = ChatTransportConfig::default();
        assert_eq!(config.dial_timeout, CONNECTION_DIAL_TIMEOUT);
        assert_eq!(config.relay_dial_timeout, RELAY_CONNECTION_DIAL_TIMEOUT);
        assert_eq!(config.path_stall_after, PATH_STALL_AFTER);
        assert_eq!(config.standby_hold, STANDBY_CONNECTION_HOLD);
        assert_eq!(config.candidate_grace, CANDIDATE_GRACE);
        assert_eq!(config.session_health_tick, SESSION_HEALTH_TICK);
        assert_eq!(config.primary_path_lost_after, PRIMARY_PATH_LOST_AFTER);
        assert!(config.candidate_grace > Duration::ZERO);
        assert!(config.candidate_grace <= config.standby_hold);
        assert!(config.session_health_tick > Duration::ZERO);
        assert!(config.primary_path_lost_after > config.session_health_tick);
        // The relay budget is the longer one, and the stall window is detectable
        // within a single delivery deadline while staying above a healthy relay
        // round trip.
        assert!(config.relay_dial_timeout > config.dial_timeout);
        assert!(config.path_stall_after > config.session_health_tick);
        assert!(config.path_stall_after < DELIVERY_TIMEOUT);
    }
}
