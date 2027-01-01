//! Iroh endpoint ownership: binding, relay and transport configuration, inbound
//! acceptance, and outbound dialing.
//!
//! One [`super::ChatTransport`] owns exactly one endpoint for the process. The
//! endpoint is the only place where local transport policy becomes a concrete
//! Iroh configuration, and Iroh fixes that configuration at bind time, so a
//! policy change replaces the endpoint rather than mutating it.
//!
//! Authorization happens here, against the authenticated Iroh `EndpointId` and
//! the local allowlist. Nothing inside a CBOR document grants transport access.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr,
    address_lookup::AddrFilter,
    endpoint::{Connection, presets},
};
use iroh_mdns_address_lookup::MdnsAddressLookup;
use n0_future::{FuturesUnordered, StreamExt};
#[cfg(test)]
use std::sync::atomic::{AtomicBool, AtomicUsize};
#[cfg(test)]
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::{Mutex, Semaphore, mpsc, oneshot, watch};
use tokio::time;

use super::framing::{read_single_document, write_document};
use super::relay_health::{RelayHistory, spawn_watcher};
use super::session::{PeerSession, QueuedDelivery};
use super::{
    CHAT_ALPN, ChatClient, ChatStartError, ChatTransport, ChatTransportConfig, CompletionSlot,
    ContactAllowlist, DELIVERY_TIMEOUT, DeliveryError, DeliveryHandle, INBOUND_STREAM_TIMEOUT,
    INCOMING_QUEUE_CAPACITY, IncomingText, MAX_INBOUND_HANDLERS, MAX_INBOUND_SESSIONS,
    MAX_INBOUND_STREAM_HANDLERS, MAX_OUTBOUND_DIALS, random_message_id, unix_ms_now,
};
use crate::domain::{contact::Grant, identity::PeerId};
use crate::logging::{self, LogFields};
use crate::network::identity::peer_id_to_endpoint_id;
use crate::protocol::{ChatFrame, MessageId, RejectionCode, WireEnvelope};

#[derive(Debug, thiserror::Error)]
pub(super) enum DialError {
    #[error("connection dial timed out")]
    TimedOut,
    #[error("timed out waiting for an outbound dial slot")]
    CapacityTimeout,
    #[error("{0}")]
    Transport(String),
}

enum InboundRefusal {
    UnknownContact,
    SessionLimit,
}

// Iroh 1.7 exposes the QUIC HANDSHAKE_DONE counter but not noq's confirmation
// future. Poll only while dialing, within the original timeout and permit.
const CONFIRMATION_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// Local ordering of handshake and attach events for a single endpoint. The
/// remote identity is unknown at accept time, so this cannot be per contact.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct HandshakeOrder(u64);

pub(super) struct TransportInner {
    pub(super) endpoint: Endpoint,
    handshake_order: AtomicU64,
    pub(super) contacts: ContactAllowlist,
    pub(super) incoming_tx: mpsc::Sender<IncomingText>,
    pub(super) connection_events_tx: mpsc::UnboundedSender<super::PeerConnectionEvent>,
    pub(super) sessions: Mutex<HashMap<EndpointId, PeerSession>>,
    pub(super) inbound_sessions: Arc<Semaphore>,
    pub(super) inbound_stream_handlers: Arc<Semaphore>,
    pub(super) inbound_connection_admissions: Arc<Semaphore>,
    pub(super) outbound_dials: Arc<Semaphore>,
    pub(super) config: ChatTransportConfig,
    /// Latest app-owned home-relay health of this endpoint.
    ///
    /// Written only by the relay health watcher task and sampled by sessions
    /// at attach and stall detection. The value describes relay connectivity, not
    /// the selected path, and never triggers a connection change by itself.
    pub(super) relay_health: watch::Sender<RelayHistory>,
    #[cfg(test)]
    pub(super) test_routes: Mutex<HashMap<EndpointId, EndpointAddr>>,
    #[cfg(test)]
    pub(super) dial_attempts: AtomicUsize,
    #[cfg(test)]
    unauthorized_texts: AtomicUsize,
    #[cfg(test)]
    submission_attempts: AtomicUsize,
    #[cfg(test)]
    pub(super) dial_peak_occupancy: AtomicUsize,
    #[cfg(test)]
    pub(super) standby_connections: AtomicUsize,
    #[cfg(test)]
    pub(super) standby_active: AtomicUsize,
    /// Connection attachments used by deliveries, in dispatch order.
    ///
    /// Test-only: the tests that prove a failed delivery never reuses its
    /// connection assert that the next delivery runs on a different connection,
    /// and the session's diagnostics do not otherwise expose which connection
    /// carried which message. A standard mutex is used because the recording call
    /// site is synchronous; only the actor that spawns deliveries writes it.
    #[cfg(test)]
    pub(super) delivery_connections: std::sync::Mutex<Vec<HandshakeOrder>>,
    /// Number of primary retirements caused by the stall detector.
    ///
    /// Test-only: the detector's only other effect is a warning event, and a
    /// healthy session must produce none of either.
    #[cfg(test)]
    pub(super) path_stall_retirements: AtomicUsize,
    /// Test-only override of the stall evidence.
    ///
    /// The test endpoint runs on loopback, where a black-holed path cannot exist
    /// and the transport counters always grow in both directions, so a delivery
    /// there also completes before any health tick. This flag makes the stall
    /// evaluation read synthetic growth that satisfies
    /// [`super::session::path_is_stalled`], and parks each outbound exchange until
    /// the session retires its connection, which is what a black-holed path looks
    /// like from the sending process. It is compiled out of production builds, so
    /// it cannot change production behaviour.
    #[cfg(test)]
    pub(super) force_path_stall: AtomicBool,
    /// Test the full local hold on loopback, where a direct primary would
    /// otherwise shorten the timer. Peer-controlled release is unchanged.
    #[cfg(test)]
    pub(super) force_standby_retention: AtomicBool,
}

impl TransportInner {
    pub(super) fn new(
        endpoint: Endpoint,
        contacts: ContactAllowlist,
        incoming_tx: mpsc::Sender<IncomingText>,
        connection_events_tx: mpsc::UnboundedSender<super::PeerConnectionEvent>,
        config: ChatTransportConfig,
    ) -> Self {
        Self {
            endpoint,
            handshake_order: AtomicU64::new(0),
            contacts,
            incoming_tx,
            connection_events_tx,
            sessions: Mutex::new(HashMap::new()),
            inbound_sessions: Arc::new(Semaphore::new(MAX_INBOUND_SESSIONS)),
            inbound_stream_handlers: Arc::new(Semaphore::new(MAX_INBOUND_STREAM_HANDLERS)),
            inbound_connection_admissions: Arc::new(Semaphore::new(MAX_INBOUND_HANDLERS)),
            outbound_dials: Arc::new(Semaphore::new(MAX_OUTBOUND_DIALS)),
            config,
            relay_health: watch::channel(RelayHistory::default()).0,
            #[cfg(test)]
            test_routes: Mutex::new(HashMap::new()),
            #[cfg(test)]
            dial_attempts: AtomicUsize::new(0),
            #[cfg(test)]
            unauthorized_texts: AtomicUsize::new(0),
            #[cfg(test)]
            submission_attempts: AtomicUsize::new(0),
            #[cfg(test)]
            dial_peak_occupancy: AtomicUsize::new(0),
            #[cfg(test)]
            standby_connections: AtomicUsize::new(0),
            #[cfg(test)]
            standby_active: AtomicUsize::new(0),
            #[cfg(test)]
            delivery_connections: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            path_stall_retirements: AtomicUsize::new(0),
            #[cfg(test)]
            force_path_stall: AtomicBool::new(false),
            #[cfg(test)]
            force_standby_retention: AtomicBool::new(false),
        }
    }

    pub(super) fn next_handshake_order(&self) -> HandshakeOrder {
        let mut current = self.handshake_order.load(Ordering::Relaxed);
        loop {
            let next = current
                .checked_add(1)
                .expect("endpoint handshake order exhausted");
            match self.handshake_order.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(previous) => return HandshakeOrder(previous),
                Err(observed) => current = observed,
            }
        }
    }

    /// Records the connection a delivery was spawned on.
    #[cfg(test)]
    pub(super) fn record_delivery_connection(&self, attached: HandshakeOrder) {
        self.delivery_connections
            .lock()
            .expect("test-only delivery connection log is never poisoned")
            .push(attached);
    }

    /// Records that the stall detector retired a primary connection.
    #[cfg(test)]
    pub(super) fn record_path_stall_retirement(&self) {
        self.path_stall_retirements.fetch_add(1, Ordering::AcqRel);
    }

    /// Records that a session retained a non-preferred connection as a candidate.
    #[cfg(test)]
    pub(super) fn record_standby_held(&self) {
        self.standby_connections.fetch_add(1, Ordering::AcqRel);
        self.standby_active.fetch_add(1, Ordering::AcqRel);
    }

    /// Records that a retained candidate left the standby set for any reason.
    #[cfg(test)]
    pub(super) fn record_standby_cleared(&self) {
        self.standby_active.fetch_sub(1, Ordering::AcqRel);
    }

    /// Reports whether this endpoint actually configures relay transports.
    ///
    /// The production endpoint follows the configured transport mode, so a mode
    /// without relays reports `false`. The test endpoint always binds with
    /// `RelayMode::Disabled`, so tests report `false` regardless of the
    /// configured mode and never wait on a readiness condition that cannot be
    /// satisfied on loopback.
    pub(super) fn relay_transports_enabled(&self) -> bool {
        #[cfg(test)]
        {
            false
        }
        #[cfg(not(test))]
        {
            self.config.path_mode.uses_relay()
        }
    }

    pub(super) async fn connect_for(
        &self,
        peer: EndpointId,
        deadline: tokio::time::Instant,
    ) -> Result<Connection, DialError> {
        let permit = time::timeout_at(deadline, self.outbound_dials.clone().acquire_owned())
            .await
            .map_err(|_| DialError::CapacityTimeout)?
            .expect("the transport never closes its dial semaphore");

        #[cfg(test)]
        {
            self.dial_attempts.fetch_add(1, Ordering::AcqRel);
            let in_flight =
                MAX_OUTBOUND_DIALS.saturating_sub(self.outbound_dials.available_permits());
            self.dial_peak_occupancy
                .fetch_max(in_flight, Ordering::AcqRel);
        }

        if tokio::time::Instant::now() >= deadline {
            drop(permit);
            return Err(DialError::CapacityTimeout);
        }

        let addr = self.dial_addr_for(peer).await;
        logging::log_event(
            "transport",
            "connection_dial_started",
            LogFields::default()
                .peer_str(peer.to_string())
                .detail("path_mode", self.config.path_mode.as_str()),
        );
        let connection = time::timeout_at(deadline, async {
            let connection = self.endpoint.connect(addr, CHAT_ALPN).await
                .map_err(|error| DialError::Transport(error.to_string()))?;
            // A freshly restarted client can finish TLS before its peer even
            // receives the final flight. Wait for transport confirmation, not
            // application presence or a message receipt (RFC 9001 §4.1.2).
            while connection.stats().frame_rx.handshake_done == 0 {
                tokio::select! {
                    error = connection.closed() => return Err(DialError::Transport(error.to_string())),
                    _ = time::sleep(CONFIRMATION_POLL) => {}
                }
            }
            Ok(connection)
        }).await.map_err(|_| DialError::TimedOut)??;
        drop(permit);
        self.log_connection_snapshot(
            "transport",
            "connection_dial_succeeded",
            peer,
            None,
            &connection,
            None,
        );
        logging::log_event(
            "transport",
            "connection_dial_finished",
            LogFields::default()
                .peer_str(peer.to_string())
                .connection(connection.stable_id())
                .status("ok"),
        );
        Ok(connection)
    }

    async fn dial_addr_for(&self, peer: EndpointId) -> EndpointAddr {
        #[cfg(test)]
        {
            if let Some(addr) = self.test_routes.lock().await.get(&peer).cloned() {
                return addr;
            }
        }
        EndpointAddr::new(peer)
    }

    pub(super) fn log_connection_snapshot(
        &self,
        component: &'static str,
        event: &'static str,
        peer: EndpointId,
        message_id: Option<&MessageId>,
        connection: &Connection,
        stream_id: Option<u64>,
    ) {
        let mut fields = LogFields::default()
            .peer_str(peer.to_string())
            .connection(connection.stable_id())
            .detail("path_mode", self.config.path_mode.as_str());
        if let Some(message_id) = message_id {
            fields = fields.message(message_id);
        }
        if let Some(stream_id) = stream_id {
            fields = fields.stream(stream_id);
        }
        if let Some(path) = connection.paths().iter().find(|path| path.is_selected()) {
            let counters = super::path_diagnostics::path_counters(&path);
            let selected =
                super::path_diagnostics::selected_path_from_transport_addr(path.remote_addr());
            fields = fields
                .detail("path_kind", selected.kind.as_str())
                .detail("path_id", path.id().to_string())
                .detail("rtt_ms", counters.rtt.as_millis().to_string())
                .detail("udp_tx_bytes", counters.tx_bytes.to_string())
                .detail("udp_tx_datagrams", counters.tx_datagrams.to_string())
                .detail("udp_rx_bytes", counters.rx_bytes.to_string())
                .detail("udp_rx_datagrams", counters.rx_datagrams.to_string())
                .detail("lost_packets", counters.lost_packets.to_string());
            if let Some(remote) = selected.remote_address {
                fields = fields.detail("path_remote", remote);
            }
        } else {
            fields = fields.detail("path_kind", "unknown");
        }
        logging::log_event(component, event, fields);
    }

    pub(super) fn emit_connection_event(&self, event: super::PeerConnectionEvent) {
        let _ = self.connection_events_tx.send(event);
    }

    async fn session_for_inbound(
        self: &Arc<Self>,
        peer: EndpointId,
        captured: Option<Grant>,
    ) -> Result<PeerSession, InboundRefusal> {
        let mut sessions = self.sessions.lock().await;
        let grant = captured.ok_or(InboundRefusal::UnknownContact)?;
        let _permission = self
            .contacts
            .authorise(peer, grant)
            .await
            .ok_or(InboundRefusal::UnknownContact)?;
        if let Some(session) = sessions.get(&peer) {
            assert_eq!(session.grant, grant);
            return Ok(session.clone());
        }
        let permit = self
            .inbound_sessions
            .clone()
            .try_acquire_owned()
            .map_err(|_| InboundRefusal::SessionLimit)?;
        let session = PeerSession::spawn(peer, grant, self.clone(), Some(permit), false);
        sessions.insert(peer, session.clone());
        Ok(session)
    }

    /// An inbound handshake can win the race with contact initialization.
    /// Existing actors already own their connection and recovery schedule.
    pub(super) async fn ensure_outbound_session(self: &Arc<Self>, peer: EndpointId, grant: Grant) {
        let mut sessions = self.sessions.lock().await;
        let _permission = self
            .contacts
            .authorise(peer, grant)
            .await
            .expect("initial grant remains current during bind");
        sessions
            .entry(peer)
            .or_insert_with(|| PeerSession::spawn(peer, grant, self.clone(), None, true));
    }

    async fn take_all_sessions(&self) -> Vec<PeerSession> {
        let mut sessions = self.sessions.lock().await;
        // Detached stream handlers may still be waiting for inbound capacity.
        // Finish the old receiver's publication history before draining it.
        *self.contacts.0.write().await = Arc::default();
        std::mem::take(&mut *sessions).into_values().collect()
    }

    /// Edits hold this mutex from before the durable decision through actor
    /// replacement. Keep the guard until the command enters the actor's queue.
    async fn session(
        &self,
        peer: EndpointId,
        grant: Grant,
    ) -> Result<tokio::sync::MappedMutexGuard<'_, PeerSession>, DeliveryError> {
        let sessions = self.sessions.lock().await;
        let _permission = self
            .contacts
            .authorise(peer, grant)
            .await
            .ok_or(DeliveryError::NotAContact)?;
        tokio::sync::MutexGuard::try_map(sessions, |sessions| {
            sessions
                .get_mut(&peer)
                .filter(|session| session.grant == grant)
        })
        .map_err(|_| DeliveryError::PeerNotConnected)
    }
}

/// Direct-only discovery publishes the public endpoint ID on the LAN. Keep
/// public addresses, shared carrier/VPN space and relay URLs out of its records.
fn lan_addresses() -> AddrFilter {
    AddrFilter::new(|addresses| {
        std::borrow::Cow::Owned(
            addresses
                .iter()
                .filter(|address| match address {
                    TransportAddr::Ip(std::net::SocketAddr::V4(addr)) => {
                        addr.ip().is_private() || addr.ip().is_link_local()
                    }
                    TransportAddr::Ip(std::net::SocketAddr::V6(addr)) => {
                        addr.ip().is_unicast_link_local()
                    }
                    _ => false,
                })
                .cloned()
                .collect(),
        )
    })
}

/// Builds the production Iroh endpoint builder for one transport configuration.
///
/// This is the single place that translates Rathole's transport policy into Iroh
/// builder calls, so a fresh start and a runtime rebind construct exactly the
/// same endpoint.
///
/// `relays` is the locally enabled relay set. A relay-using mode with no enabled
/// relay is a configuration error, not something to paper over: substituting
/// Iroh's built-in map would make "disable every relay" a no-op that silently
/// contradicts what the user configured and what the TUI displayed.
///
/// The mode's [`TransportPlan`] drives both decisions — which preset is used and
/// whether direct IP transports are removed — so the mapping from user-visible
/// mode to transport composition has exactly one definition.
fn endpoint_builder(
    secret_key: SecretKey,
    config: &ChatTransportConfig,
    relays: &[iroh::RelayUrl],
) -> Result<iroh::endpoint::Builder, ChatStartError> {
    let plan = config.path_mode.transport_plan();
    if plan.relay && relays.is_empty() {
        return Err(ChatStartError::NoEnabledRelay {
            mode: config.path_mode.as_str(),
        });
    }
    let mut builder = if plan.relay {
        Endpoint::builder(presets::N0).relay_mode(RelayMode::custom(relays.iter().cloned()))
    } else {
        // The default pkarr publisher filters out IP addresses. With relays
        // disabled, two fresh clients otherwise have no advertised route.
        Endpoint::builder(presets::N0DisableRelay)
            .address_lookup(MdnsAddressLookup::builder().addr_filter(lan_addresses()))
    };
    builder = builder
        .secret_key(secret_key)
        .alpns(vec![CHAT_ALPN.to_vec()]);
    if !plan.direct_ip {
        builder = builder.clear_ip_transports();
    }
    Ok(builder)
}

/// Converts configured relay servers into the relay URLs Iroh accepts.
///
/// Disabled entries are dropped because they are local policy. An unusable URL is
/// an error naming the offending entry: every input boundary (settings validation
/// on load, the add-relay modal on entry) already rejects such a value, so
/// reaching this point with one means the configuration was not validated where
/// it should have been, and the transport must not silently drop it.
pub fn relay_urls_from_servers(
    servers: &[crate::domain::relay::RelayServer],
) -> Result<Vec<iroh::RelayUrl>, ChatStartError> {
    servers
        .iter()
        .enumerate()
        .filter(|(_, server)| server.enabled)
        .map(|(index, server)| {
            super::parse_public_relay_url(&server.url)
                .map_err(|reason| ChatStartError::UnusableRelay { index, reason })
        })
        .collect()
}

pub(super) async fn bind(
    secret_key: SecretKey,
    contacts: ContactAllowlist,
    config: ChatTransportConfig,
    relays: Vec<iroh::RelayUrl>,
) -> Result<
    (
        ChatTransport,
        ChatClient,
        mpsc::Receiver<IncomingText>,
        mpsc::UnboundedReceiver<super::PeerConnectionEvent>,
    ),
    ChatStartError,
> {
    #[cfg(not(test))]
    let endpoint = endpoint_builder(secret_key, &config, &relays)?
        .bind()
        .await
        .map_err(|error| ChatStartError::Bind(error.to_string()))?;

    #[cfg(test)]
    let endpoint = {
        // Tests never exercise relays: they bind a loopback-only endpoint so the
        // suite stays hermetic and deterministic. Relay and discovery behaviour
        // is covered by address-lookup tests instead.
        let _ = (secret_key.clone(), &config, &relays);
        Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .alpns(vec![CHAT_ALPN.to_vec()])
            .relay_mode(iroh::RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .map_err(|error| ChatStartError::Bind(error.to_string()))?
            .bind()
            .await
            .map_err(|error| ChatStartError::Bind(error.to_string()))?
    };

    let (incoming_tx, incoming_rx) = mpsc::channel(INCOMING_QUEUE_CAPACITY);
    let (connection_events_tx, connection_events_rx) = mpsc::unbounded_channel();
    logging::log_event(
        "transport",
        "transport_bound",
        LogFields::default()
            .detail("endpoint_id", endpoint.id().to_string())
            .detail("path_mode", config.path_mode.as_str()),
    );
    let inner = Arc::new(TransportInner::new(
        endpoint,
        contacts,
        incoming_tx,
        connection_events_tx,
        config,
    ));
    for (&peer, &grant) in inner.contacts.snapshot().await.iter() {
        inner.ensure_outbound_session(peer, grant).await;
    }
    let accept_task = tokio::spawn(accept_loop(inner.clone()));
    let relay_health_task = spawn_watcher(
        inner.endpoint.clone(),
        inner.relay_transports_enabled(),
        inner.relay_health.clone(),
    );
    Ok((
        ChatTransport::new(inner.clone(), accept_task, relay_health_task),
        ChatClient::new(inner),
        incoming_rx,
        connection_events_rx,
    ))
}

async fn accept_loop(inner: Arc<TransportInner>) {
    // Keep handshakes owned by the accept loop. Joining this loop during
    // shutdown must prevent any later insertion into the session map.
    let mut handshakes = FuturesUnordered::new();
    loop {
        let incoming = tokio::select! {
            incoming = inner.endpoint.accept() => match incoming {
                Some(incoming) => incoming,
                None => break,
            },
            _ = handshakes.next(), if !handshakes.is_empty() => continue,
        };
        let started = inner.next_handshake_order();
        // Read the transport-level origin before the handshake starts. It is the
        // only attribution available when the handshake itself fails, which is
        // exactly the case that otherwise leaves an unattributable rejection in
        // the log. It is diagnostic data: authorization still uses the
        // authenticated `EndpointId` of an established connection, never this.
        let remote_addr = format!("{:?}", incoming.remote_addr());
        let remote_addr_validated = incoming.remote_addr_validated().to_string();
        let Some(admission) = inner
            .inbound_connection_admissions
            .clone()
            .try_acquire_owned()
            .ok()
        else {
            logging::log_warn(
                "transport",
                "connection_rejected",
                LogFields::default()
                    .reason("inbound_handler_budget")
                    .detail("remote_addr", remote_addr),
            );
            incoming.refuse();
            continue;
        };
        let inner = inner.clone();
        let captured = inner.contacts.snapshot().await;
        handshakes.push(async move {
            let connection = match incoming.await {
                Ok(connection) => connection,
                Err(error) => {
                    logging::log_warn(
                        "transport",
                        "incoming_connection_failed",
                        LogFields::default()
                            .error(&error)
                            .detail("remote_addr", remote_addr)
                            .detail("remote_addr_validated", remote_addr_validated),
                    );
                    return;
                }
            };
            let peer = connection.remote_id();
            let connection_id = connection.stable_id();
            logging::log_event(
                "transport",
                "connection_accepted",
                LogFields::default()
                    .peer_str(peer.to_string())
                    .connection(connection_id)
                    .direction("inbound"),
            );
            let session = match inner
                .session_for_inbound(peer, captured.get(&peer).copied())
                .await
            {
                Ok(session) => session,
                Err(refusal) => {
                    let fields = LogFields::default()
                        .peer_str(peer.to_string())
                        .connection(connection_id);
                    match refusal {
                        InboundRefusal::UnknownContact => {
                            logging::log_warn(
                                "transport",
                                "connection_rejected",
                                fields.reason("unknown_contact"),
                            );
                            handle_unauthorised_connection(connection, &inner).await;
                        }
                        InboundRefusal::SessionLimit => {
                            logging::log_warn(
                                "transport",
                                "connection_rejected",
                                fields.reason("inbound_session_budget"),
                            );
                            connection.close(0u32.into(), b"inbound session budget exceeded");
                        }
                    }
                    return;
                }
            };
            drop(admission);
            logging::log_event(
                "transport",
                "connection_authorized",
                LogFields::default()
                    .peer_str(peer.to_string())
                    .connection(connection_id),
            );
            session.attach_inbound(connection, started);
        });
    }
}

async fn handle_unauthorised_connection(connection: Connection, _inner: &TransportInner) {
    let peer = connection.remote_id();
    let connection_id = connection.stable_id();
    let accepted = time::timeout(INBOUND_STREAM_TIMEOUT, connection.accept_bi()).await;
    let (mut send, mut recv) = match accepted {
        Ok(Ok(pair)) => pair,
        _ => {
            connection.close(0u32.into(), b"unauthorised");
            return;
        }
    };
    let stream_id = u64::from(send.id());
    let envelope =
        match time::timeout(INBOUND_STREAM_TIMEOUT, read_single_document(&mut recv)).await {
            Ok(Ok(envelope)) => envelope,
            _ => {
                let _ = send.reset(0u32.into());
                let _ = recv.stop(0u32.into());
                connection.close(0u32.into(), b"unauthorised");
                return;
            }
        };
    let ChatFrame::Text { message_id, .. } = envelope.frame else {
        let _ = send.reset(0u32.into());
        let _ = recv.stop(0u32.into());
        connection.close(0u32.into(), b"unauthorised");
        return;
    };
    #[cfg(test)]
    _inner.unauthorized_texts.fetch_add(1, Ordering::AcqRel);
    logging::log_event(
        "transport",
        "text_frame_received_from_unknown_contact",
        LogFields::default()
            .peer_str(peer.to_string())
            .connection(connection_id)
            .message(&message_id)
            .stream(stream_id),
    );
    let rejected = WireEnvelope::new(ChatFrame::rejected(
        message_id,
        RejectionCode::UnknownContact,
    ));
    let fields = LogFields::default()
        .peer_str(peer.to_string())
        .connection(connection_id)
        .message(&message_id)
        .stream(stream_id)
        .reason("unknown_contact");
    let reply = async {
        write_document(&mut send, &rejected).await?;
        send.finish()?;
        if let Some(code) = send.stopped().await? {
            anyhow::bail!("peer stopped rejection stream with code {code}");
        }
        Ok::<(), anyhow::Error>(())
    };
    match time::timeout(INBOUND_STREAM_TIMEOUT, reply).await {
        Ok(Ok(())) => logging::log_event("transport", "rejection_sent", fields),
        Ok(Err(error)) => logging::log_warn("transport", "rejection_failed", fields.error(error)),
        Err(_) => logging::log_warn(
            "transport",
            "rejection_failed",
            fields.error("rejection write timed out"),
        ),
    }
    connection.close(0u32.into(), b"unauthorised");
}

/// Finish every session even when one actor failed. Reporting a worker error
/// must never skip cleanup of another peer or the endpoint.
async fn stop_sessions(
    sessions: Vec<PeerSession>,
    reason: DeliveryError,
    failures: &mut Vec<String>,
) {
    for session in sessions {
        if let Err(error) = session.shutdown(reason.clone()).await {
            failures.push(format!("peer session: {error}"));
        }
    }
}

fn shutdown_result(failures: Vec<String>) -> Result<(), ChatStartError> {
    if failures.is_empty() {
        Ok(())
    } else {
        Err(ChatStartError::Shutdown(failures.join(", ")))
    }
}

impl ChatTransport {
    pub(super) fn new(
        inner: Arc<TransportInner>,
        accept_task: tokio::task::JoinHandle<()>,
        relay_health_task: tokio::task::JoinHandle<()>,
    ) -> Self {
        Self {
            inner,
            accept_task,
            relay_health_task,
        }
    }

    /// Starts a transport with the shipped relay set and default mode.
    pub async fn start(
        secret_key: SecretKey,
        contacts: impl IntoIterator<Item = (PeerId, Grant)>,
    ) -> Result<
        (
            Self,
            ChatClient,
            mpsc::Receiver<IncomingText>,
            mpsc::UnboundedReceiver<super::PeerConnectionEvent>,
        ),
        ChatStartError,
    > {
        Self::start_with_config(
            secret_key,
            contacts,
            ChatTransportConfig::default(),
            relay_urls_from_servers(&crate::domain::relay::built_in_relays())?,
        )
        .await
    }

    /// Starts the chat transport for one configuration and relay set.
    ///
    /// `relays` carries the locally enabled relay URLs. An empty list is only
    /// valid for a mode that disables relays.
    pub async fn start_with_config(
        secret_key: SecretKey,
        contacts: impl IntoIterator<Item = (PeerId, Grant)>,
        config: ChatTransportConfig,
        relays: Vec<iroh::RelayUrl>,
    ) -> Result<
        (
            Self,
            ChatClient,
            mpsc::Receiver<IncomingText>,
            mpsc::UnboundedReceiver<super::PeerConnectionEvent>,
        ),
        ChatStartError,
    > {
        let contacts = contacts.into_iter().collect::<Vec<_>>();
        logging::log_event(
            "transport",
            "transport_start_requested",
            LogFields::default()
                .contacts(contacts.len())
                .detail("path_mode", config.path_mode.as_str())
                .detail("relay_count", relays.len().to_string()),
        );
        let contacts = ContactAllowlist::new(contacts)
            .map_err(|error| ChatStartError::InvalidContact(error.to_string()))?;
        bind(secret_key, contacts, config, relays).await
    }

    pub async fn replace_contacts(
        &self,
        contacts: impl IntoIterator<Item = (PeerId, Grant)>,
    ) -> Result<(), ChatStartError> {
        self.edit_contacts(|| ((), contacts)).await?.1
    }

    /// Keep a synchronous permissions decision and publication indivisible
    /// to all admission checks. Cleanup errors follow an applied decision.
    pub(crate) async fn edit_contacts<T, P: IntoIterator<Item = (PeerId, Grant)>>(
        &self,
        decide: impl FnOnce() -> (T, P),
    ) -> Result<(T, Result<(), ChatStartError>), ChatStartError> {
        let mut sessions = self.inner.sessions.lock().await;
        let (outcome, added, removed) = self
            .inner
            .contacts
            .edit(decide)
            .await
            .map_err(|error| ChatStartError::InvalidContact(error.to_string()))?;
        let retired = removed
            .iter()
            .filter_map(|peer| sessions.remove(peer))
            .collect();
        for (peer, grant) in added {
            assert!(
                sessions
                    .insert(
                        peer,
                        PeerSession::spawn(peer, grant, self.inner.clone(), None, true)
                    )
                    .is_none()
            );
        }
        drop(sessions);
        let mut failures = Vec::new();
        stop_sessions(retired, DeliveryError::NotAContact, &mut failures).await;
        logging::log_event(
            "transport",
            "contact_allowlist_replaced",
            LogFields::default().detail("removed_count", removed.len().to_string()),
        );
        Ok((outcome, shutdown_result(failures)))
    }

    pub async fn shutdown(self) -> Result<(), ChatStartError> {
        let Self {
            inner,
            accept_task,
            relay_health_task,
        } = self;
        logging::log_event(
            "transport",
            "transport_shutdown_requested",
            LogFields::default(),
        );
        let mut failures = Vec::new();
        for (name, task) in [
            ("accept loop", accept_task),
            ("relay health watcher", relay_health_task),
        ] {
            task.abort();
            if let Err(error) = task.await
                && !error.is_cancelled()
            {
                failures.push(format!("{name}: {error}"));
            }
        }
        stop_sessions(
            inner.take_all_sessions().await,
            DeliveryError::ShutDown,
            &mut failures,
        )
        .await;
        inner.endpoint.close().await;
        logging::log_event(
            "transport",
            "transport_shutdown_completed",
            LogFields::default().status(if failures.is_empty() { "ok" } else { "error" }),
        );
        shutdown_result(failures)
    }

    #[cfg(test)]
    pub(crate) fn endpoint(&self) -> &Endpoint {
        &self.inner.endpoint
    }

    #[cfg(test)]
    pub(super) fn inner(&self) -> &Arc<TransportInner> {
        &self.inner
    }

    #[cfg(test)]
    pub(crate) async fn install_test_route(&self, peer: EndpointId, address: EndpointAddr) {
        self.inner.test_routes.lock().await.insert(peer, address);
    }

    #[cfg(test)]
    pub(crate) async fn abort_session_for_test(&self, peer: EndpointId) {
        let session = self.inner.sessions.lock().await[&peer].clone();
        session.abort_actor().await;
    }

    #[cfg(test)]
    pub(crate) async fn drop_session_for_test(&self, peer: EndpointId) {
        let session = self.inner.sessions.lock().await.remove(&peer);
        if let Some(session) = session {
            session
                .shutdown(DeliveryError::ShutDown)
                .await
                .expect("test session shutdown");
        }
    }

    /// Closes a session's primary connection through iroh's normal close path.
    ///
    /// Used by tests that need the actor to observe a real `ConnectionClosed`
    /// event for the primary, rather than a synthetic selection change.
    #[cfg(test)]
    pub(crate) async fn drop_primary_for_test(&self, peer: EndpointId) {
        let session = self.inner.sessions.lock().await.get(&peer).cloned();
        if let Some(session) = session {
            session.request_primary_drop();
        }
    }

    #[cfg(test)]
    pub(crate) fn unauthorized_text_count(&self) -> usize {
        self.inner.unauthorized_texts.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn submission_attempt_count(&self) -> usize {
        self.inner.submission_attempts.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn dial_attempt_count(&self) -> usize {
        self.inner.dial_attempts.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn dial_peak_occupancy(&self) -> usize {
        self.inner.dial_peak_occupancy.load(Ordering::Acquire)
    }

    /// Includes both timed candidates and alternatives waiting for the peer.
    #[cfg(test)]
    pub(crate) fn standby_connection_count(&self) -> usize {
        self.inner.standby_connections.load(Ordering::Acquire)
    }

    /// Number of retained candidates that are currently held.
    #[cfg(test)]
    pub(crate) fn standby_active_count(&self) -> usize {
        self.inner.standby_active.load(Ordering::Acquire)
    }

    /// Overrides the standby decision for this test transport.
    #[cfg(test)]
    pub(crate) fn set_force_standby_retention(&self, forced: bool) {
        self.inner
            .force_standby_retention
            .store(forced, Ordering::Release);
    }

    /// Overrides the stall evidence for this test transport.
    ///
    /// While set, every stall evaluation reads synthetic counter growth that
    /// satisfies the stall predicate, so the detector's retirement and recovery
    /// can be exercised on loopback.
    #[cfg(test)]
    pub(crate) fn set_force_path_stall(&self, forced: bool) {
        self.inner.force_path_stall.store(forced, Ordering::Release);
    }

    /// Number of primary retirements caused by the stall detector.
    #[cfg(test)]
    pub(crate) fn path_stall_retirement_count(&self) -> usize {
        self.inner.path_stall_retirements.load(Ordering::Acquire)
    }

    /// Attachment order identifies connections even after Iroh recycles a stable ID.
    #[cfg(test)]
    pub(super) fn delivery_connection_ids(&self) -> Vec<HandshakeOrder> {
        self.inner
            .delivery_connections
            .lock()
            .expect("test-only delivery connection log is never poisoned")
            .clone()
    }
}

impl ChatClient {
    pub(super) fn new(inner: Arc<TransportInner>) -> Self {
        Self { inner }
    }

    pub async fn connection_state(
        &self,
        peer_id: &PeerId,
        grant: Grant,
    ) -> Option<crate::domain::connection::ContactConnectionState> {
        let endpoint_id = peer_id_to_endpoint_id(peer_id).ok()?;
        Some(
            self.inner
                .session(endpoint_id, grant)
                .await
                .ok()?
                .connection_state(),
        )
    }

    /// Requests an immediate outbound reconnect attempt for one local contact.
    ///
    /// This is the explicit user-facing recovery action. It is meaningful only
    /// for a contact whose session exists: an unknown or removed contact returns
    /// [`DeliveryError::NotAContact`]. A live primary is retired first, so the
    /// call is a deterministic manual exit even while the session reports
    /// `Connected`; the call still succeeds when an attempt is already in flight.
    ///
    /// The call does not wait for the attempt's outcome. The resulting state and
    /// recovery diagnostics are published through the transport's connection
    /// event stream like any scheduled attempt.
    pub async fn request_dial(&self, peer_id: &PeerId, grant: Grant) -> Result<(), DeliveryError> {
        let endpoint_id =
            peer_id_to_endpoint_id(peer_id).map_err(|_| DeliveryError::NotAContact)?;
        self.inner
            .session(endpoint_id, grant)
            .await?
            .request_outbound_dial();
        Ok(())
    }

    pub async fn send_text(
        &self,
        peer_id: PeerId,
        grant: Grant,
        body: impl Into<String>,
    ) -> Result<DeliveryHandle, DeliveryError> {
        #[cfg(test)]
        self.inner
            .submission_attempts
            .fetch_add(1, Ordering::AcqRel);
        let body = body.into();
        let endpoint_id =
            peer_id_to_endpoint_id(&peer_id).map_err(|_| DeliveryError::NotAContact)?;
        let session = self.inner.session(endpoint_id, grant).await?;
        match session.connection_state() {
            // Readiness is the logical Iroh connection handshake, not the
            // selected path kind. Relay-backed sessions are immediately
            // eligible; direct IP is an opportunistic transport detail.
            crate::domain::connection::ContactConnectionState::Connecting => {
                return Err(DeliveryError::PeerConnectionPending);
            }
            crate::domain::connection::ContactConnectionState::NotConnected => {
                return Err(DeliveryError::PeerNotConnected);
            }
            crate::domain::connection::ContactConnectionState::Connected => {}
        }
        let message_id = random_message_id();
        let sent_at_unix_ms = unix_ms_now();
        let envelope = WireEnvelope::new(ChatFrame::text(message_id, sent_at_unix_ms, body)?);
        let deadline = time::Instant::now() + DELIVERY_TIMEOUT;
        let queued_at = time::Instant::now();
        let (completion_tx, completion_rx) = oneshot::channel();
        let completion: CompletionSlot = Arc::new(Mutex::new(Some(completion_tx)));
        let cancellation = Arc::new(super::DeliveryCancellation::new());
        let delivery = QueuedDelivery {
            envelope,
            message_id,
            completion: completion.clone(),
            cancellation: cancellation.clone(),
            deadline,
            queued_at,
        };
        session.try_enqueue(delivery)?;
        spawn_deadline(deadline, completion, cancellation, endpoint_id, message_id);
        Ok(DeliveryHandle {
            peer_id,
            grant,
            message_id,
            sent_at_unix_ms,
            completion: completion_rx,
        })
    }
}

fn spawn_deadline(
    deadline: time::Instant,
    completion: CompletionSlot,
    cancellation: Arc<super::DeliveryCancellation>,
    peer: EndpointId,
    message_id: MessageId,
) {
    tokio::spawn(async move {
        tokio::select! {
            _ = time::sleep_until(deadline) => {
                if cancellation.cancel() {
                    logging::log_warn(
                        "session",
                        "message_delivery_timed_out",
                        LogFields::default()
                            .peer_str(peer.to_string())
                            .message(&message_id)
                            .reason("delivery_deadline"),
                    );
                    super::resolve_once(&completion, Err(DeliveryError::TimedOut)).await;
                }
            }
            _ = cancellation.wait() => {}
        }
    });
}

#[cfg(test)]
pub(super) async fn set_test_route(
    inner: &TransportInner,
    peer: EndpointId,
    address: EndpointAddr,
) {
    inner.test_routes.lock().await.insert(peer, address);
}

#[cfg(test)]
pub(super) fn inbound_session_budget(inner: &TransportInner) -> usize {
    inner.inbound_sessions.available_permits()
}

#[cfg(test)]
pub(super) async fn exhaust_inbound_session_budget(
    inner: &TransportInner,
) -> Vec<OwnedSemaphorePermit> {
    let mut permits = Vec::with_capacity(MAX_INBOUND_SESSIONS);
    for _ in 0..MAX_INBOUND_SESSIONS {
        permits.push(
            inner
                .inbound_sessions
                .clone()
                .acquire_owned()
                .await
                .expect("inbound session permit"),
        );
    }
    permits
}

#[cfg(test)]
pub(super) fn inbound_handler_budget(inner: &TransportInner) -> usize {
    inner.inbound_connection_admissions.available_permits()
}

#[cfg(test)]
pub(super) async fn exhaust_inbound_handler_budget(
    inner: &TransportInner,
) -> Vec<OwnedSemaphorePermit> {
    let mut permits = Vec::with_capacity(MAX_INBOUND_HANDLERS);
    for _ in 0..MAX_INBOUND_HANDLERS {
        permits.push(
            inner
                .inbound_connection_admissions
                .clone()
                .acquire_owned()
                .await
                .expect("inbound handler permit"),
        );
    }
    permits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::chat::IrohPathMode;

    #[tokio::test]
    async fn a_late_handshake_cannot_recreate_a_removed_session() {
        let remote = SecretKey::from_bytes(&[8; 32]);
        let peer = crate::network::identity::peer_id_from_secret(&remote);
        let grant = crate::network::chat::tests::grant();
        let (transport, client, _, _) =
            ChatTransport::start(SecretKey::from_bytes(&[9; 32]), [(peer.clone(), grant)])
                .await
                .unwrap();
        transport.replace_contacts([]).await.unwrap();
        let inner = transport.inner();
        assert!(matches!(
            inner
                .session_for_inbound(remote.public(), Some(grant))
                .await,
            Err(InboundRefusal::UnknownContact)
        ));
        assert!(client.connection_state(&peer, grant).await.is_none());
        for (contact, id) in [(2, 2), (1, 3)] {
            let replacement = crate::network::chat::tests::permission(contact, id);
            transport
                .replace_contacts([(peer.clone(), replacement)])
                .await
                .unwrap();
            assert!(matches!(
                inner
                    .session_for_inbound(remote.public(), Some(grant))
                    .await,
                Err(InboundRefusal::UnknownContact)
            ));
            assert!(client.connection_state(&peer, grant).await.is_none());
            assert!(client.connection_state(&peer, replacement).await.is_some());
            assert!(matches!(
                client.request_dial(&peer, grant).await,
                Err(DeliveryError::NotAContact)
            ));
            assert!(matches!(
                client.send_text(peer.clone(), grant, "obsolete").await,
                Err(DeliveryError::NotAContact)
            ));
        }
        transport.shutdown().await.unwrap();
    }

    #[test]
    fn direct_lookup_excludes_public_shared_and_relay_addresses() {
        let local = TransportAddr::Ip("192.168.10.8:4343".parse().unwrap());
        let addresses = vec![
            local.clone(),
            TransportAddr::Ip("100.64.1.1:4343".parse().unwrap()),
            TransportAddr::Ip("203.0.113.1:4343".parse().unwrap()),
            TransportAddr::Ip("[2001:db8::1]:4343".parse().unwrap()),
            TransportAddr::Relay("https://relay.example.test.".parse().unwrap()),
        ];
        assert_eq!(*lan_addresses().apply(&addresses), [local]);
    }

    #[test]
    fn production_builder_requires_an_enabled_relay_only_for_relay_modes() {
        for mode in [
            IrohPathMode::Auto,
            IrohPathMode::RelayOnly,
            IrohPathMode::DirectOnly,
        ] {
            let config = ChatTransportConfig {
                path_mode: mode,
                ..Default::default()
            };
            let result = endpoint_builder(SecretKey::from_bytes(&[1; 32]), &config, &[]);
            if mode.uses_relay() {
                assert!(matches!(result, Err(ChatStartError::NoEnabledRelay { .. })));
            } else {
                result.expect("direct-only mode does not need relay configuration");
            }
        }
    }
}
