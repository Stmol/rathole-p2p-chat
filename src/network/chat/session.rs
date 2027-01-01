//! Per-peer session actor, connection ownership, and delivery orchestration.
//!
//! This module is the sole owner of the lifecycle for one authenticated Iroh
//! peer: it serializes outgoing queue admission, selects and drains connections,
//! coordinates exactly-once completion, schedules bounded outbound reconnection,
//! and publishes existing connection and path diagnostics. Delivery framing,
//! receipt validation, authorization order, and stream reset policy remain in
//! [`super::delivery`]; Iroh stream finish and reset primitives remain in
//! [`super::iroh_stream`]. All actor mutation occurs on its Tokio task. Spawned
//! I/O tasks communicate results through [`SessionControl`], so a malformed
//! stream cannot directly close a healthy connection or publish a spurious
//! disconnected state.
//!
//! ## Recovery invariant
//!
//! While the contact exists in the local allowlist, the application is running,
//! and the configured transport mode can reach the peer at all, this actor is
//! responsible for re-establishing the logical session without user action. A
//! failed dial or a lost connection schedules a bounded, jittered retry instead
//! of ending the session's attempts.
//!
//! Recovery re-establishes the *connection* only. It never re-sends an admitted
//! message whose outcome is unknown, because the v1 protocol has no receiver-side
//! deduplication and a blind resend could duplicate a delivered message.

use std::{
    collections::VecDeque,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant as StdInstant},
};

use iroh::{
    EndpointId,
    endpoint::{Connection, PathEvent, PathId},
};
use n0_future::StreamExt;
use rand::RngExt;
use tokio::{
    sync::{Mutex, OwnedSemaphorePermit, mpsc, watch},
    task::JoinHandle,
    time::Instant,
};

#[cfg(test)]
use super::IrohPathMode;
use super::delivery::{
    DeliveryStage, DeliveryStream, inbound_exchange, outbound_exchange, with_deadline,
};
use super::iroh_stream::IrohDeliveryStream;
use super::path_diagnostics::{
    SelectedPathCounters, connection_has_selected_path, path_event_details, selected_path_counters,
    selected_path_from_connection,
};
use super::relay_health::RelayHistory;
use super::transport::{DialError, HandshakeOrder, TransportInner};
use super::{
    CompletionSlot, DeliveryCancellation, DeliveryError, DeliveryReceipt, DialRetryPolicy,
    INBOUND_STREAM_TIMEOUT, MAX_STANDBY_CONNECTIONS_PER_PEER, OUTGOING_QUEUE_CAPACITY,
    PeerConnectionEvent, TransportPlan, resolve_once,
};
use crate::domain::{
    connection::{ContactConnectionState, SelectedPath, SelectedPathKind},
    contact::Grant,
    identity::PeerId,
};
use crate::logging::{self, LogFields};
use crate::protocol::{MessageId, WireEnvelope};

/// An accepted outbound command and the bounds governing its eventual exchange.
///
/// The producer transfers ownership to [`PeerSession::try_enqueue`], then the
/// session actor owns the command until it resolves `completion` once. `envelope`
/// is the already-validated wire request, while `message_id` is retained for
/// queue and diagnostic correlation. `deadline` is absolute and includes
/// queueing; `cancellation` is shared with stream I/O to arbitrate races without
/// extending delivery lifetime.
#[derive(Clone)]
pub(super) struct QueuedDelivery {
    /// Validated text envelope consumed by the outbound delivery policy.
    pub(super) envelope: WireEnvelope,
    /// Stable message identity used for completion matching and diagnostics.
    pub(super) message_id: MessageId,
    /// One-shot receiver resolved by the actor with the terminal result.
    pub(super) completion: CompletionSlot,
    /// Shared cancellation latch consulted by queue and stream stages.
    pub(super) cancellation: Arc<DeliveryCancellation>,
    /// Absolute local-delivery bound, including queue wait and network I/O.
    pub(super) deadline: Instant,
    /// Monotonic enqueue timestamp used only to report queue wait duration.
    pub(super) queued_at: Instant,
}

/// Handle for sending commands to one asynchronously running peer session.
///
/// Clones share a bounded outbound sender, actor control channel, queue counter,
/// and external state watch receiver. The handle never owns an Iroh connection;
/// `shutdown` transfers termination intent to the actor and waits for its task,
/// which cancels active and queued completions. Calls are safe from concurrent
/// Tokio tasks. Queue and shutdown errors are returned to callers rather than
/// silently losing a command.
#[derive(Clone)]
pub(super) struct PeerSession {
    pub(super) grant: Grant,
    tx: mpsc::Sender<QueuedDelivery>,
    control: mpsc::UnboundedSender<SessionControl>,
    join: Arc<Mutex<Option<JoinHandle<()>>>>,
    queued: Arc<AtomicUsize>,
    state: watch::Receiver<ContactConnectionState>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum SessionState {
    Disconnected,
    Connecting,
    Connected,
    Closing,
}

impl SessionState {
    fn as_external(self) -> Option<ContactConnectionState> {
        match self {
            Self::Connecting => Some(ContactConnectionState::Connecting),
            Self::Connected => Some(ContactConnectionState::Connected),
            Self::Disconnected => Some(ContactConnectionState::NotConnected),
            Self::Closing => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum ConnectionOrigin {
    Inbound { started: HandshakeOrder },
    Outbound,
}

#[derive(Clone, Copy)]
enum PromotionReason {
    PathSelected,
    PrimaryClosed,
    PeerRedial,
}

impl PromotionReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::PathSelected => "path_selected",
            Self::PrimaryClosed => "primary_closed",
            Self::PeerRedial => "peer_redial",
        }
    }
}

impl ConnectionOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Inbound { .. } => "inbound",
            Self::Outbound => "outbound",
        }
    }
}

struct ConnectionSlot {
    connection: Connection,
    liveness: PathLiveness,
    origin: ConnectionOrigin,
    attached: HandshakeOrder,
    relay_at_attach: RelayHistory,
    stop_accept: watch::Sender<bool>,
    active_handlers: usize,
    active_outbound: usize,
    /// When the connection was attached.
    ///
    /// Distinguishes a young candidate, whose path snapshot may not yet reflect
    /// the transport's choice, from one the transport has had time to commit to.
    created_at: Instant,
    /// Local release deadline. A standby without one waits for the other
    /// endpoint to decide which of two opposite dials to close.
    hold_until: Option<Instant>,
}

struct ActiveDelivery {
    command: QueuedDelivery,
    connection: Connection,
    task: JoinHandle<()>,
    stall_window: PathStallWindow,
    /// Follow the stream's connection through promotion of another primary.
    relay_at_attach: RelayHistory,
}

impl ActiveDelivery {
    async fn abort(self, reason: DeliveryError) {
        self.task.abort();
        self.command.cancellation.cancel();
        resolve_once(&self.command.completion, Err(reason)).await;
    }
}

enum SessionControl {
    Attach {
        connection: Connection,
        origin: ConnectionOrigin,
    },
    DialFinished {
        result: Result<Connection, DialError>,
    },
    RetryDue,
    ConnectionClosed {
        connection: Connection,
        reason: String,
    },
    AcceptLoopStopped,
    InboundStream {
        connection_id: usize,
        send: iroh::endpoint::SendStream,
        recv: iroh::endpoint::RecvStream,
        permit: OwnedSemaphorePermit,
    },
    InboundFinished {
        connection_id: usize,
    },
    OutboundFinished {
        message_id: MessageId,
        connection_id: usize,
        retirement: Option<&'static str>,
    },
    PathChanged {
        connection: Connection,
        selected: Option<PathId>,
    },
    Shutdown(DeliveryError),
    StartOutboundDial,
    /// Test-only request to close the current primary connection.
    ///
    /// Closing the connection, rather than faking a missing selection, makes the
    /// actor observe exactly the `ConnectionClosed` event iroh emits for a real
    /// close.
    #[cfg(test)]
    DropPrimaryForTest,
}

impl PeerSession {
    /// Spawns the actor that owns a locally configured contact's peer lifecycle.
    ///
    /// `peer` is the authenticated endpoint identity, `inner` supplies shared
    /// transport resources, and `session_permit` limits the lifetime of inbound
    /// sessions. If `start_outbound` is true, the actor begins connecting and
    /// keeps retrying with bounded backoff until it succeeds or the session shuts
    /// down; otherwise it waits for an inbound connection or an explicit request.
    /// The returned handle is immediately usable and initially reports
    /// `Connecting` or `NotConnected` consistently with that choice. Spawn failure
    /// is not representable in Tokio's API; later network failures are surfaced
    /// through delivery handles and connection diagnostics.
    pub(super) fn spawn(
        peer: EndpointId,
        grant: Grant,
        inner: Arc<TransportInner>,
        session_permit: Option<OwnedSemaphorePermit>,
        start_outbound: bool,
    ) -> Self {
        let (tx, rx) = mpsc::channel(OUTGOING_QUEUE_CAPACITY);
        let (control, control_rx) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let queued_for_actor = queued.clone();
        let actor_control = control.clone();
        let initial_state = if start_outbound {
            ContactConnectionState::Connecting
        } else {
            ContactConnectionState::NotConnected
        };
        let (state_tx, state_rx) = watch::channel(initial_state);
        let join = tokio::spawn(async move {
            let mut actor = SessionActor::new(
                peer,
                grant,
                inner,
                rx,
                control_rx,
                actor_control,
                session_permit,
                queued_for_actor,
                state_tx,
                start_outbound,
            );
            actor.run().await;
        });
        Self {
            grant,
            tx,
            control,
            join: Arc::new(Mutex::new(Some(join))),
            queued,
            state: state_rx,
        }
    }

    /// Returns the latest externally visible state published by the actor.
    ///
    /// The value is a local watch snapshot, not remote presence or a guarantee
    /// that a future stream will open. It is lock-free and may race with a later
    /// actor transition, as expected for observational state.
    pub(super) fn connection_state(&self) -> ContactConnectionState {
        *self.state.borrow()
    }

    /// Attempts to reserve and enqueue one outbound delivery without awaiting.
    ///
    /// Reservation updates the shared counter before sending so concurrent
    /// callers cannot exceed the configured capacity. A full queue returns
    /// [`DeliveryError::QueueFull`], and a stopped actor returns
    /// [`DeliveryError::ShutDown`]; on either failure the reservation is released.
    /// Successful commands become actor-owned and will receive exactly one
    /// terminal completion.
    pub(super) fn try_enqueue(&self, delivery: QueuedDelivery) -> Result<(), DeliveryError> {
        let mut current = self.queued.load(Ordering::Acquire);
        loop {
            if current >= OUTGOING_QUEUE_CAPACITY {
                return Err(DeliveryError::QueueFull);
            }
            match self.queued.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
        match self.tx.try_send(delivery) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.queued.fetch_sub(1, Ordering::AcqRel);
                Err(DeliveryError::QueueFull)
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.queued.fetch_sub(1, Ordering::AcqRel);
                Err(DeliveryError::ShutDown)
            }
        }
    }

    /// Transfers an authenticated inbound Iroh connection to the session actor.
    ///
    /// The actor applies deterministic primary/draining selection. If shutdown
    /// has already begun, it closes the connection instead. This non-blocking
    /// request intentionally has no caller-visible error because a closed actor
    /// already represents a terminal session lifecycle.
    pub(super) fn attach_inbound(&self, connection: Connection, started: HandshakeOrder) {
        let _ = self.control.send(SessionControl::Attach {
            connection,
            origin: ConnectionOrigin::Inbound { started },
        });
    }

    /// Requests an immediate outbound dial attempt for one contact session.
    ///
    /// This is the explicit user-facing recovery action. Unlike a scheduled retry
    /// it clears the accumulated failure count, and unlike a dial for a session
    /// without a primary it retires a live primary first, so the request is a
    /// deterministic manual exit when automatic recovery did not run. Any
    /// attempt already in flight is reused. The method is fire-and-forget;
    /// dial outcomes appear through normal diagnostics and delivery results.
    pub(super) fn request_outbound_dial(&self) {
        let _ = self.control.send(SessionControl::StartOutboundDial);
    }

    /// Closes the primary connection through the actor's normal close path.
    ///
    /// Used only by tests that need iroh's real `ConnectionClosed` event for the
    /// primary rather than a synthetic selection change.
    #[cfg(test)]
    pub(super) fn request_primary_drop(&self) {
        let _ = self.control.send(SessionControl::DropPrimaryForTest);
    }

    #[cfg(test)]
    pub(super) async fn abort_actor(&self) {
        self.join
            .lock()
            .await
            .as_ref()
            .expect("live session")
            .abort();
    }

    /// Shuts down the actor and waits for all session-owned work to finish.
    ///
    /// `reason` is cloned into every active or queued delivery that must be
    /// completed during termination. The first caller consumes and awaits the
    /// join handle; concurrent or later callers only send the idempotent shutdown
    /// control message. The join reports abnormal actor termination.
    pub(super) async fn shutdown(
        &self,
        reason: DeliveryError,
    ) -> Result<(), tokio::task::JoinError> {
        let _ = self.control.send(SessionControl::Shutdown(reason));
        if let Some(join) = self.join.lock().await.take() {
            join.await?;
        }
        Ok(())
    }
}

/// The actor owns the handshake future, including its dial permit. Polling it
/// by reference preserves it across control events. Dropping it during shutdown
/// releases the permit even if the handshake has not reached its deadline.
enum DialWork {
    Idle,
    Scheduled(Instant),
    InFlight(Pin<Box<dyn Future<Output = Result<Connection, DialError>> + Send>>),
}

/// Outbound work and recovery diagnostics for one contact session.
struct DialPlan {
    work: DialWork,
    /// Consecutive failed attempts since the last successful connection.
    failures: u32,
    /// Most recent dial failure, retained for diagnostics only.
    last_error: Option<&'static str>,
}

impl DialPlan {
    /// Creates a plan with no attempt in flight and nothing scheduled.
    fn new() -> Self {
        Self {
            work: DialWork::Idle,
            failures: 0,
            last_error: None,
        }
    }

    fn next_at(&self) -> Option<Instant> {
        match self.work {
            DialWork::Scheduled(at) => Some(at),
            DialWork::Idle | DialWork::InFlight(_) => None,
        }
    }

    async fn next_event(&mut self) -> SessionControl {
        let event = match &mut self.work {
            DialWork::Idle => std::future::pending().await,
            DialWork::Scheduled(at) => {
                tokio::time::sleep_until(*at).await;
                SessionControl::RetryDue
            }
            DialWork::InFlight(attempt) => SessionControl::DialFinished {
                result: attempt.await,
            },
        };
        self.work = DialWork::Idle;
        event
    }

    /// Records a failed attempt: increments the failure count and stores the
    /// error text, leaving scheduling to the caller.
    fn record_failure(&mut self, error: &'static str) {
        self.failures = self.failures.saturating_add(1);
        self.last_error = Some(error);
    }

    /// Cancel backoff, preserving a simultaneous outbound attempt because its
    /// client-side connection can still supply a direct path.
    fn record_success(&mut self) {
        if matches!(self.work, DialWork::Scheduled(_)) {
            self.work = DialWork::Idle;
        }
        self.failures = 0;
        self.last_error = None;
    }
}

/// Returns the un-jittered backoff for a failure count.
///
/// The first failure uses [`DialRetryPolicy::initial_backoff`] and every further
/// consecutive failure doubles it, capped at [`DialRetryPolicy::max_backoff`].
/// `failures` of zero is treated as one so callers cannot accidentally skip the
/// initial delay.
fn dial_backoff_base(policy: DialRetryPolicy, failures: u32) -> Duration {
    // Saturating at six doublings keeps the shift well inside the configured
    // cap for any sane `initial_backoff` while avoiding overflow.
    let doublings = failures.saturating_sub(1).min(6);
    policy
        .initial_backoff
        .saturating_mul(1_u32 << doublings)
        .min(policy.max_backoff)
}

/// Returns the backoff actually applied before the next attempt.
///
/// The deterministic base from [`dial_backoff_base`] is scaled by [`jitter`] so
/// that two peers which lost the same connection do not dial each other in
/// lockstep.
fn dial_backoff(policy: DialRetryPolicy, failures: u32) -> Duration {
    jitter(dial_backoff_base(policy, failures))
}

/// Scales `duration` by a random factor in `[80, 120]` percent.
///
/// Zero-length durations stay zero, so a policy that disables a delay is not
/// turned into a positive one.
fn jitter(duration: Duration) -> Duration {
    let percent = 80 + rand::rng().random::<u64>() % 41;
    let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(millis.saturating_mul(percent) / 100)
}

/// Sleeps until `at`, or never completes when no attempt is scheduled.
///
/// Used as the recovery-timer branch of the actor's `select!`. Representing "no
/// schedule" as a pending future keeps the branch permanently disabled without
/// requiring an extra boolean guard in the select.
async fn wait_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Performs the readiness wait and one bounded dial attempt for `peer`.
///
/// The task first waits, bounded by [`DialRetryPolicy::transport_ready_timeout`],
/// for at least one home relay when `wait_for_relay` is set. `Endpoint::bind`
/// returns before Iroh has selected a relay, so dialing immediately after bind
/// competes with relay selection; the wait removes that race for the first
/// attempt of a session. The wait is skipped when the transport mode has no
/// relays, because Iroh's readiness future would then never complete.
///
/// The dial itself then receives a fresh budget from [`dial_timeout_for`] so
/// relay readiness cannot consume the handshake budget.
async fn run_dial_attempt(
    inner: Arc<TransportInner>,
    peer: EndpointId,
    wait_for_relay: bool,
) -> Result<Connection, DialError> {
    if wait_for_relay {
        let ready = tokio::time::timeout(
            inner.config.retry.transport_ready_timeout,
            inner.endpoint.online(),
        )
        .await;
        logging::log_event(
            "session",
            "transport_ready_wait_finished",
            LogFields::default()
                .peer_str(peer.to_string())
                .status(if ready.is_ok() { "ready" } else { "timeout" }),
        );
    }
    let deadline =
        Instant::now() + dial_timeout_for(inner.relay_transports_enabled(), inner.config);
    inner.connect_for(peer, deadline).await
}

/// Returns the outbound dial budget for one transport plan.
///
/// A plan that may use a relay gets
/// [`ChatTransportConfig::relay_dial_timeout`], because the relay connection that
/// carries the handshake must itself be established first; a plan without relays
/// gets the shorter [`ChatTransportConfig::dial_timeout`]. Selection is one pure
/// rule rather than a per-call-site choice, and `relay_transports_enabled` is the
/// transport's report of what its bound endpoint actually configures — the test
/// endpoint configures no relays, so tests always take the direct budget.
///
/// The invariant on both budgets: neither may abort a handshake that is
/// completing, because an abort is visible on the other peer as
/// `aborted by peer: ... closed during the handshake` and leaves the two peers
/// disagreeing about whether they are connected.
#[must_use]
fn dial_timeout_for(
    relay_transports_enabled: bool,
    config: super::ChatTransportConfig,
) -> Duration {
    if relay_transports_enabled {
        config.relay_dial_timeout
    } else {
        config.dial_timeout
    }
}

struct SessionActor {
    peer: EndpointId,
    grant: Grant,
    inner: Arc<TransportInner>,
    rx: mpsc::Receiver<QueuedDelivery>,
    control_rx: mpsc::UnboundedReceiver<SessionControl>,
    control: mpsc::UnboundedSender<SessionControl>,
    session_permit: Option<OwnedSemaphorePermit>,
    queue: VecDeque<QueuedDelivery>,
    state: SessionState,
    state_tx: watch::Sender<ContactConnectionState>,
    /// Logical session start for the current externally `Connected` period.
    connected_since: Option<StdInstant>,
    primary: Option<ConnectionSlot>,
    /// One alternative can serve NAT traversal or wait for the other peer
    /// to release a simultaneous dial. Only the primary opens new streams.
    standby: Vec<ConnectionSlot>,
    draining: Vec<ConnectionSlot>,
    active: Option<ActiveDelivery>,
    /// Outbound dial scheduling and recovery diagnostics for this session.
    dial: DialPlan,
    /// Whether this session has ever reached `Connected`.
    ///
    /// Gates the bounded relay-readiness wait to the first attempt only: after a
    /// first successful connection, Iroh owns relay connectivity and a repeated
    /// readiness wait would only add latency to each retry.
    has_connected_once: bool,
    start_outbound: bool,
    stopping: bool,
    queued: Arc<AtomicUsize>,
    /// When the periodic selection and loss re-evaluation last ran.
    ///
    /// Stored as an absolute instant so a busy control channel can delay a tick
    /// but never reset its period, unlike a freshly created sleep.
    last_health_tick: Instant,
}

impl SessionActor {
    #[allow(clippy::too_many_arguments)]
    fn new(
        peer: EndpointId,
        grant: Grant,
        inner: Arc<TransportInner>,
        rx: mpsc::Receiver<QueuedDelivery>,
        control_rx: mpsc::UnboundedReceiver<SessionControl>,
        control: mpsc::UnboundedSender<SessionControl>,
        session_permit: Option<OwnedSemaphorePermit>,
        queued: Arc<AtomicUsize>,
        state_tx: watch::Sender<ContactConnectionState>,
        start_outbound: bool,
    ) -> Self {
        Self {
            peer,
            grant,
            inner,
            rx,
            control_rx,
            control,
            session_permit,
            queue: VecDeque::new(),
            state: SessionState::Disconnected,
            state_tx,
            connected_since: None,
            primary: None,
            standby: Vec::new(),
            draining: Vec::new(),
            active: None,
            dial: DialPlan::new(),
            has_connected_once: false,
            start_outbound,
            stopping: false,
            queued,
            last_health_tick: Instant::now(),
        }
    }

    async fn run(&mut self) {
        if self.start_outbound {
            self.begin_dial();
        }
        while !self.stopping {
            self.start_next_if_possible().await;
            let release_at = self.next_release_deadline();
            let health_at = self.last_health_tick + self.inner.config.session_health_tick;
            tokio::select! {
                control = self.control_rx.recv() => {
                    match control {
                        Some(control) => self.handle_control(control).await,
                        None => self.finish_shutdown(DeliveryError::ShutDown).await,
                    }
                }
                event = self.dial.next_event() => self.handle_control(event).await,
                delivery = self.rx.recv() => {
                    match delivery {
                        Some(delivery) => self.queue.push_back(delivery),
                        None => self.finish_shutdown(DeliveryError::ShutDown).await,
                    }
                }
                _ = wait_until(release_at) => {
                    self.release_expired_standby().await;
                    self.close_draining_finished();
                }
                // Health tick: iroh emits no event when a connection loses the
                // selected path, so the session re-reads the snapshots on a fixed
                // period to follow the transport and to notice a connection that
                // stopped carrying data without closing. The deadline is absolute
                // so a busy control channel delays a tick without moving its
                // period.
                _ = tokio::time::sleep_until(health_at) => {
                    self.last_health_tick = Instant::now();
                    self.on_health_tick().await;
                }
            }
        }
    }

    async fn handle_control(&mut self, control: SessionControl) {
        match control {
            SessionControl::Attach { connection, origin } => {
                self.attach_connection(connection, origin).await;
            }
            SessionControl::RetryDue => self.begin_dial(),
            SessionControl::DialFinished { result } => {
                match result {
                    Ok(connection) => {
                        self.attach_connection(connection, ConnectionOrigin::Outbound)
                            .await;
                    }
                    Err(error) => {
                        logging::log_warn(
                            "session",
                            match error {
                                DialError::TimedOut | DialError::CapacityTimeout => {
                                    "connection_dial_timed_out"
                                }
                                DialError::Transport(_) => "connection_dial_finished",
                            },
                            LogFields::default()
                                .peer_str(self.peer.to_string())
                                .reason(error.to_string())
                                .status("error"),
                        );
                        // A simultaneous inbound handshake may already have
                        // supplied a working primary. Only the attempt failed.
                        if self.primary.is_some() {
                            return;
                        }
                        self.dial.record_failure(match error {
                            DialError::TimedOut => "Connection attempt timed out",
                            DialError::CapacityTimeout => {
                                "Timed out waiting for an outbound dial slot"
                            }
                            DialError::Transport(_) => "Transport connection failed",
                        });
                        // Schedule before publishing so the state-change update
                        // already carries the retry deadline, and so an
                        // unchanged state needs only the explicit refresh below.
                        self.schedule_retry(false);
                        if !self.log_state(SessionState::Disconnected) {
                            self.publish_diagnostics();
                        }
                    }
                }
            }
            SessionControl::ConnectionClosed { connection, reason } => {
                self.connection_closed(connection, reason).await;
            }
            SessionControl::AcceptLoopStopped => {
                self.close_draining_finished();
            }
            SessionControl::InboundStream {
                connection_id,
                send,
                recv,
                permit,
            } => {
                if let Some(slot) = self.find_slot_mut(connection_id) {
                    slot.active_handlers += 1;
                    let connection = slot.connection.clone();
                    let peer = self.peer;
                    let grant = self.grant;
                    let inner = self.inner.clone();
                    let control = self.control.clone();
                    tokio::spawn(async move {
                        handle_inbound_stream(
                            peer,
                            grant,
                            inner,
                            connection,
                            connection_id,
                            send,
                            recv,
                        )
                        .await;
                        drop(permit);
                        let _ = control.send(SessionControl::InboundFinished { connection_id });
                    });
                } else {
                    let mut stream = IrohDeliveryStream::new(send, recv);
                    stream.reset();
                    drop(permit);
                }
            }
            SessionControl::InboundFinished { connection_id } => {
                if let Some(slot) = self.find_slot_mut(connection_id) {
                    slot.active_handlers = slot.active_handlers.saturating_sub(1);
                }
                self.close_draining_finished();
            }
            SessionControl::OutboundFinished {
                message_id,
                connection_id,
                retirement,
            } => {
                if let Some(slot) = self.find_slot_mut(connection_id) {
                    slot.active_outbound = slot.active_outbound.saturating_sub(1);
                }
                let finished = self.active.take_if(|active| {
                    active.command.message_id == message_id
                        && active.connection.stable_id() == connection_id
                });
                if let Some(active) = finished
                    && let Some(reason) = retirement
                {
                    // A stream can observe the close before the monitor.
                    // Retiring the whole pair here would discard the peer's
                    // surviving connection and make recovery order-dependent.
                    if let Some(closed) = active.connection.close_reason() {
                        self.connection_closed(active.connection, format!("{closed:?}"))
                            .await;
                    } else {
                        self.retire_connection(
                            connection_id,
                            ConnectionRetirement::DeliveryOutcomeUnknown { reason },
                        )
                        .await;
                    }
                }
                self.close_draining_finished();
            }
            SessionControl::PathChanged {
                connection,
                selected,
            } => {
                self.reconcile_closed_primary().await;
                self.on_path_changed(connection.stable_id(), selected);
            }
            SessionControl::Shutdown(reason) => {
                self.finish_shutdown(reason).await;
            }
            SessionControl::StartOutboundDial => {
                // An explicit request represents deliberate user intent, so it
                // clears the escalated backoff and attempts immediately. A live
                // primary blocks a dial, so it is retired first: the request is
                // the deterministic manual exit when automatic recovery did not
                // run.
                self.dial.failures = 0;
                if let Some(primary) = self.primary.take() {
                    self.release_standby("manual_reconnect");
                    self.log_state(SessionState::Disconnected);
                    self.start_draining(primary);
                }
                self.begin_dial();
            }
            #[cfg(test)]
            SessionControl::DropPrimaryForTest => {
                if let Some(primary) = self.primary.as_ref() {
                    primary.connection.close(0u32.into(), b"test primary drop");
                }
            }
        }
    }

    async fn start_next_if_possible(&mut self) {
        if self.active.is_some() {
            return;
        }
        while let Some(command) = self.queue.pop_front() {
            if command.cancellation.is_cancelled() {
                self.release_queued_slot();
                continue;
            }
            if Instant::now() >= command.deadline {
                self.release_queued_slot();
                finish_command(&command, Err(DeliveryError::TimedOut)).await;
                continue;
            }
            self.reconcile_closed_primary().await;
            let inner = self.inner.clone();
            let Some(_permission) = inner.contacts.authorise(self.peer, self.grant).await else {
                self.release_queued_slot();
                finish_command(&command, Err(DeliveryError::NotAContact)).await;
                continue;
            };
            let Some(primary) = self.primary.as_mut() else {
                if self.recovery_is_pending() {
                    // The session is re-establishing its connection, so a message
                    // that was already admitted stays queued for the next
                    // connection instead of being failed for a momentary absence
                    // of the primary. Its own delivery deadline still bounds the
                    // wait. The command is put back untouched: its queue slot is
                    // still reserved.
                    self.queue.push_front(command);
                    return;
                }
                self.release_queued_slot();
                finish_command(&command, Err(DeliveryError::PeerNotConnected)).await;
                continue;
            };
            primary.active_outbound += 1;
            #[cfg(test)]
            self.inner.record_delivery_connection(primary.attached);
            let connection = primary.connection.clone();
            let relay_at_attach = primary.relay_at_attach;
            self.release_queued_slot();
            self.active = Some(self.spawn_active_delivery(command, connection, relay_at_attach));
            return;
        }
    }

    /// Reports whether a dial attempt is running or scheduled.
    ///
    /// Recovery is pending while the session still intends to reconnect, which is
    /// the condition under which a queued message must wait rather than fail.
    fn recovery_is_pending(&self) -> bool {
        !matches!(self.dial.work, DialWork::Idle)
    }

    fn spawn_active_delivery(
        &mut self,
        command: QueuedDelivery,
        connection: Connection,
        relay_at_attach: RelayHistory,
    ) -> ActiveDelivery {
        // The stream task can transmit on another worker as soon as it is spawned.
        let stall_window = PathStallWindow {
            baseline: selected_path_counters(&connection),
            since: Instant::now(),
        };
        let task = spawn_outbound_stream(
            self.peer,
            self.inner.clone(),
            connection.clone(),
            command.clone(),
            self.control.clone(),
        );
        ActiveDelivery {
            command,
            connection,
            task,
            stall_window,
            relay_at_attach,
        }
    }

    /// Starts exactly one bounded outbound attempt when the session can use one.
    ///
    /// An existing outbound handshake becomes the recovery attempt if the
    /// simultaneous inbound primary closes or the user requests a reconnect.
    ///
    /// The bounded relay-readiness wait applies only before this session's first
    /// successful connection, where Iroh may not have selected a relay yet.
    fn begin_dial(&mut self) {
        if self.stopping || self.primary.is_some() {
            return;
        }
        if !matches!(self.dial.work, DialWork::InFlight(_)) {
            let wait_for_relay = !self.has_connected_once && self.inner.relay_transports_enabled();
            self.dial.work = DialWork::InFlight(Box::pin(run_dial_attempt(
                self.inner.clone(),
                self.peer,
                wait_for_relay,
            )));
        }
        if !self.log_state(SessionState::Connecting) {
            // The coarse state did not change, but the attempt bookkeeping did.
            self.publish_diagnostics();
        }
    }

    /// Schedules the next outbound attempt unless the session is stopping.
    ///
    /// `after_loss` selects the shorter reconnect delay used when an established
    /// connection was lost; a failed dial instead uses the geometric backoff for
    /// the current consecutive failure count. Both delays carry jitter so two
    /// peers that lost the same connection do not dial in lockstep.
    fn schedule_retry(&mut self, after_loss: bool) {
        if self.stopping || self.primary.is_some() {
            // Nothing to recover: a primary exists, or the session is ending.
            return;
        }
        if matches!(self.dial.work, DialWork::InFlight(_)) {
            self.log_state(SessionState::Connecting);
            return;
        }
        let policy = self.inner.config.retry;
        let delay = if after_loss {
            jitter(policy.reconnect_delay)
        } else {
            dial_backoff(policy, self.dial.failures)
        };
        self.dial.work = DialWork::Scheduled(Instant::now() + delay);
        logging::log_warn(
            "session",
            "dial_retry_scheduled",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .reason(if after_loss {
                    "connection_lost"
                } else {
                    "dial_failed"
                })
                .detail("attempt", self.dial.failures.to_string())
                .detail("backoff_ms", delay.as_millis().to_string()),
        );
    }

    async fn attach_connection(&mut self, connection: Connection, origin: ConnectionOrigin) {
        let connection_id = connection.stable_id();
        let candidate_preferred = is_preferred(self.inner.endpoint.id(), self.peer, origin);
        let (stop_accept, stop_rx) = watch::channel(false);
        let slot = ConnectionSlot {
            connection: connection.clone(),
            liveness: PathLiveness::new(&connection),
            origin,
            attached: self.inner.next_handshake_order(),
            relay_at_attach: *self.inner.relay_health.borrow(),
            stop_accept,
            active_handlers: 0,
            active_outbound: 0,
            created_at: Instant::now(),
            hold_until: None,
        };
        self.inner.log_connection_snapshot(
            "session",
            "peer_connection_attached",
            self.peer,
            None,
            &connection,
            None,
        );
        logging::log_event(
            "session",
            "peer_connection_attached",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .connection(connection_id)
                .direction(origin.as_str())
                .detail("preferred", candidate_preferred.to_string()),
        );
        spawn_connection_tasks(
            self.peer,
            self.inner.clone(),
            connection.clone(),
            origin,
            stop_rx,
            self.control.clone(),
        );

        // A peer can restart while its old connection still has a route.
        // Only the accepting side observes when the new attempt arrived.
        if let ConnectionOrigin::Inbound { started } = origin
            && self
                .primary
                .as_ref()
                .is_some_and(|current| started > current.attached)
        {
            self.release_standby(PromotionReason::PeerRedial.as_str());
            self.promote_primary(slot, PromotionReason::PeerRedial);
            self.observe_liveness();
            return;
        }
        let replace = match self.primary.as_ref() {
            None => true,
            Some(current) => {
                let current_preferred =
                    is_preferred(self.inner.endpoint.id(), self.peer, current.origin);
                candidate_preferred && !current_preferred
            }
        };
        if replace {
            // A primary connection ends the need to dial, so pending recovery is
            // cancelled and the failure history is cleared before the transition
            // is published; the resulting update therefore carries clean
            // recovery diagnostics.
            self.has_connected_once = true;
            self.dial.record_success();
            if let Some(old) = self.primary.replace(slot) {
                self.hold_connection(old);
            }
            logging::log_event(
                "session",
                "peer_connection_selected",
                LogFields::default()
                    .peer_str(self.peer.to_string())
                    .connection(connection_id)
                    .direction(origin.as_str()),
            );
            if self.state == SessionState::Connected {
                // Primary replacement while already connected: refresh path
                // diagnostics without resetting the logical session timestamp.
                self.refresh_primary_path_diagnostics();
            } else if !self.log_state(SessionState::Connected) {
                // Defensive: a transition that did not publish still needs the
                // cleared recovery diagnostics observed by the UI.
                self.publish_diagnostics();
            }
        } else {
            self.hold_connection(slot);
        }
        self.observe_liveness();
    }

    /// Only the lower ID expires opposite dials. One endpoint can see a
    /// redial while the other sees overlapping attempts. Two independent
    /// timers could then close both primaries. The higher ID keeps one
    /// alternative until the peer closes either connection or we replace it.
    fn hold_connection(&mut self, mut slot: ConnectionSlot) {
        let primary = self
            .primary
            .as_ref()
            .expect("a duplicate requires a primary");
        let opposite = matches!(primary.origin, ConnectionOrigin::Outbound)
            != matches!(slot.origin, ConnectionOrigin::Outbound);
        let fields = LogFields::default()
            .peer_str(self.peer.to_string())
            .connection(slot.connection.stable_id())
            .direction(slot.origin.as_str());
        let fields = if opposite && self.inner.endpoint.id() > self.peer {
            slot.hold_until = None;
            fields.detail("hold_kind", "peer_selection")
        } else if let Some((hold, hold_kind)) =
            self.candidate_hold_decision(selected_path_from_connection(&primary.connection).kind)
        {
            slot.hold_until = Some(Instant::now() + hold);
            fields
                .detail("hold_ms", hold.as_millis().to_string())
                .detail("hold_kind", hold_kind)
        } else {
            self.allow_inbound_grace(slot);
            return;
        };
        logging::log_event("session", "peer_connection_standby", fields);
        #[cfg(test)]
        self.inner.record_standby_held();
        while self.standby.len() >= MAX_STANDBY_CONNECTIONS_PER_PEER {
            let displaced = self.standby.remove(0);
            self.release_standby_slot(displaced, "displaced");
        }
        self.standby.push(slot);
    }

    /// A peer may already be sending its first text on the superseded
    /// connection. Give one such connection grace without allowing promotion.
    fn allow_inbound_grace(&mut self, mut slot: ConnectionSlot) {
        for previous in &mut self.draining {
            if previous.hold_until.take().is_some() {
                previous.stop_accept.send_replace(true);
            }
        }
        let grace = self.inner.config.candidate_grace;
        slot.hold_until = Some(Instant::now() + grace);
        logging::log_event(
            "session",
            "peer_connection_inbound_grace",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .connection(slot.connection.stable_id())
                .detail("grace_ms", grace.as_millis().to_string()),
        );
        self.draining.push(slot);
        self.close_draining_finished();
    }

    /// Returns the candidate hold window and its diagnostic kind.
    ///
    /// The window follows the pure [`candidate_hold`] rule. Test builds can
    /// override it to the full [`super::ChatTransportConfig::standby_hold`],
    /// because the test endpoint has no relay path and a loopback primary always
    /// reports direct.
    fn candidate_hold_decision(
        &self,
        primary_path: SelectedPathKind,
    ) -> Option<(Duration, &'static str)> {
        #[cfg(test)]
        if self
            .inner
            .force_standby_retention
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Some((self.inner.config.standby_hold, "hold"));
        }
        candidate_hold(
            self.inner.config.path_mode.transport_plan(),
            primary_path,
            self.inner.config.candidate_grace,
            self.inner.config.standby_hold,
        )
        .map(|hold| {
            let kind = if primary_path == SelectedPathKind::DirectIp {
                "grace"
            } else {
                "hold"
            };
            (hold, kind)
        })
    }

    /// Releases the retained candidates whose hold window has elapsed.
    async fn release_expired_standby(&mut self) {
        self.reconcile_closed_primary().await;
        let now = Instant::now();
        let mut retained = Vec::with_capacity(self.standby.len());
        for slot in std::mem::take(&mut self.standby) {
            if slot.hold_until.is_some_and(|deadline| deadline <= now) {
                self.release_standby_slot(slot, "hold_expired");
            } else {
                retained.push(slot);
            }
        }
        self.standby = retained;
    }

    /// Releases timed NAT candidates a direct primary has made redundant.
    /// A duplicate waiting for peer selection has no local release deadline.
    ///
    /// A candidate younger than [`super::ChatTransportConfig::candidate_grace`]
    /// is kept: the direct-path snapshot may belong to a connection the transport
    /// is about to abandon, and releasing the young candidate would remove the
    /// only client-side connection available for a NAT-traversal round. Such a
    /// candidate still leaves the standby set at its own hold deadline.
    fn release_standby_for_direct_primary(&mut self) {
        let now = Instant::now();
        let grace = self.inner.config.candidate_grace;
        let mut retained = Vec::with_capacity(self.standby.len());
        for slot in std::mem::take(&mut self.standby) {
            if slot.hold_until.is_some() && now.saturating_duration_since(slot.created_at) >= grace
            {
                self.release_standby_slot(slot, "direct_path_selected");
            } else {
                retained.push(slot);
            }
        }
        self.standby = retained;
    }

    fn release_standby(&mut self, reason: &'static str) {
        while let Some(slot) = self.standby.pop() {
            self.release_standby_slot(slot, reason);
        }
    }

    fn release_standby_slot(&mut self, slot: ConnectionSlot, reason: &'static str) {
        logging::log_event(
            "session",
            "peer_connection_standby_released",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .connection(slot.connection.stable_id())
                .direction(slot.origin.as_str())
                .reason(reason),
        );
        #[cfg(test)]
        self.inner.record_standby_cleared();
        self.start_draining(slot);
    }

    fn next_release_deadline(&self) -> Option<Instant> {
        self.standby
            .iter()
            .chain(&self.draining)
            .filter_map(|slot| slot.hold_until)
            .min()
    }

    fn start_draining(&mut self, mut slot: ConnectionSlot) {
        slot.hold_until = None;
        slot.stop_accept.send_replace(true);
        logging::log_event(
            "session",
            "peer_connection_draining",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .connection(slot.connection.stable_id())
                .direction(slot.origin.as_str())
                .detail("active_stream_handlers", slot.active_handlers.to_string())
                .detail("active_outbound_streams", slot.active_outbound.to_string()),
        );
        self.draining.push(slot);
        self.close_draining_finished();
    }

    /// The monitor's close notification can still be queued when a delivery
    /// or a standby release becomes ready.
    async fn reconcile_closed_primary(&mut self) {
        if let Some(primary) = &self.primary
            && let Some(reason) = primary.connection.close_reason()
        {
            self.connection_closed(primary.connection.clone(), format!("{reason:?}"))
                .await;
        }
    }

    /// Keep the Iroh handle alive until the event is consumed. Its stable ID
    /// can be reused once the last handle is dropped. A second observation
    /// of the same close finds no slot and has no further side effects.
    async fn connection_closed(&mut self, connection: Connection, reason: String) {
        let connection_id = connection.stable_id();
        let was_primary = self
            .primary
            .as_ref()
            .is_some_and(|slot| slot.connection.stable_id() == connection_id);
        if was_primary {
            // Drop the closed primary before promoting, so a closed connection can
            // never be retained as a candidate.
            self.primary = None;
            if !self.promote_live_standby() {
                self.log_state(SessionState::Disconnected);
            }
        } else if let Some(index) = self
            .standby
            .iter()
            .position(|slot| slot.connection.stable_id() == connection_id)
        {
            // Losing a candidate is not a session event: the primary still
            // carries traffic, so no state change and no retry is scheduled.
            self.standby.swap_remove(index);
            #[cfg(test)]
            self.inner.record_standby_cleared();
        } else if let Some(index) = self
            .draining
            .iter()
            .position(|slot| slot.connection.stable_id() == connection_id)
        {
            self.draining.swap_remove(index);
        } else {
            return;
        }
        self.inner.log_connection_snapshot(
            "session",
            "peer_connection_lost_snapshot",
            self.peer,
            None,
            &connection,
            None,
        );
        logging::log_event(
            "session",
            "peer_connection_lost",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .connection(connection_id)
                .reason(&reason),
        );
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.connection.stable_id() == connection_id)
            && let Some(active) = self.active.take()
        {
            active.abort(DeliveryError::Transport(reason.clone())).await;
        }
        // Losing the working connection is itself a recovery trigger. It counts
        // as one failure so the scheduled delay is the short reconnect delay,
        // and an escalation only happens if the following dial also fails.
        if was_primary && self.primary.is_none() {
            self.dial.record_failure("Connection lost");
            self.schedule_retry(true);
            self.publish_diagnostics();
        }
    }

    fn find_slot_mut(&mut self, connection_id: usize) -> Option<&mut ConnectionSlot> {
        if self
            .primary
            .as_ref()
            .is_some_and(|slot| slot.connection.stable_id() == connection_id)
        {
            return self.primary.as_mut();
        }
        if let Some(index) = self
            .standby
            .iter()
            .position(|slot| slot.connection.stable_id() == connection_id)
        {
            return self.standby.get_mut(index);
        }
        self.draining
            .iter_mut()
            .find(|slot| slot.connection.stable_id() == connection_id)
    }

    fn close_draining_finished(&mut self) {
        let now = Instant::now();
        self.draining.retain_mut(|slot| {
            if let Some(deadline) = slot.hold_until {
                if deadline > now {
                    return true;
                }
                slot.hold_until = None;
                slot.stop_accept.send_replace(true);
            }
            if slot.active_handlers == 0 && slot.active_outbound == 0 {
                slot.connection.close(0u32.into(), b"draining complete");
                return false;
            }
            true
        });
    }

    async fn finish_shutdown(&mut self, reason: DeliveryError) {
        self.rx.close();
        self.control_rx.close();
        if self.state != SessionState::Closing {
            self.log_state(SessionState::Closing);
        }
        self.stopping = true;
        self.dial.work = DialWork::Idle;
        if let Some(active) = self.active.take() {
            active.abort(reason.clone()).await;
        }
        while let Some(command) = self.queue.pop_front() {
            self.release_queued_slot();
            finish_command(&command, Err(reason.clone())).await;
        }
        while let Ok(command) = self.rx.try_recv() {
            self.release_queued_slot();
            finish_command(&command, Err(reason.clone())).await;
        }
        if let Some(primary) = self.primary.take() {
            primary.connection.close(0u32.into(), b"session shutdown");
        }
        for standby in self.standby.drain(..) {
            #[cfg(test)]
            self.inner.record_standby_cleared();
            standby.connection.close(0u32.into(), b"session shutdown");
        }
        for draining in self.draining.drain(..) {
            draining.connection.close(0u32.into(), b"session shutdown");
        }
        self.session_permit.take();
    }

    fn release_queued_slot(&self) {
        self.queued.fetch_sub(1, Ordering::AcqRel);
    }

    /// Applies, logs, and publishes a session-state transition.
    ///
    /// Returns `true` when the state actually changed and an external update was
    /// published, and `false` for a no-op. Callers that also refresh recovery
    /// diagnostics use the result to avoid publishing a duplicate update for the
    /// same transition.
    fn log_state(&mut self, state: SessionState) -> bool {
        if self.state == state {
            return false;
        }
        self.state = state;
        logging::log_event(
            "session",
            "peer_session_state_changed",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .status(format!("{state:?}")),
        );
        if let Some(external) = state.as_external() {
            self.publish_external_state(external);
        }
        true
    }

    /// Publishes an enriched connection update for the current external state.
    ///
    /// Records `connected_since` on the first transition to `Connected`, reuses it
    /// for later Connected publishes (including path refreshes), and clears it on
    /// `NotConnected` / `Connecting`.
    fn publish_external_state(&mut self, state: ContactConnectionState) {
        let (selected_path, connected_since) = match state {
            ContactConnectionState::Connected => {
                if self.connected_since.is_none() {
                    self.connected_since = Some(StdInstant::now());
                }
                let selected_path = self
                    .primary
                    .as_ref()
                    .map(|slot| selected_path_from_connection(&slot.connection))
                    .unwrap_or_else(SelectedPath::unknown);
                (selected_path, self.connected_since)
            }
            ContactConnectionState::Connecting | ContactConnectionState::NotConnected => {
                self.connected_since = None;
                (SelectedPath::unknown(), None)
            }
        };
        let _ = self.state_tx.send(state);
        let event = self.connection_event(state, selected_path, connected_since);
        self.inner.emit_connection_event(event);
    }

    /// Republishes the current external state with refreshed recovery diagnostics.
    ///
    /// Used after scheduling or clearing a retry, when the coarse state does not
    /// change but the attempt count or the time to the next attempt does. Does
    /// nothing while the session is closing, because `Closing` has no external
    /// representation.
    fn publish_diagnostics(&mut self) {
        let Some(state) = self.state.as_external() else {
            return;
        };
        self.publish_external_state(state);
    }

    /// Builds one runtime connection update for the actor's current dial plan.
    ///
    /// Recovery fields are read at call time from [`DialPlan`], so every publish
    /// path — state transitions, path refreshes, retry scheduling, and explicit
    /// reconnect requests — reports consistent diagnostics without duplicating
    /// the mapping.
    fn connection_event(
        &self,
        state: ContactConnectionState,
        selected_path: SelectedPath,
        connected_since: Option<StdInstant>,
    ) -> PeerConnectionEvent {
        PeerConnectionEvent {
            grant: self.grant,
            peer_id: PeerId::from_canonical(self.peer.to_string()),
            state,
            selected_path,
            connected_since,
            dial_failures: self.dial.failures,
            // The scheduled deadline is a Tokio instant for timer use; published
            // diagnostics use the standard instant type so application and TUI
            // data never depend on the Tokio runtime.
            next_dial_at: self.dial.next_at().map(Instant::into_std),
            last_dial_error: self.dial.last_error,
        }
    }

    /// Republishes the primary connection's selected-path snapshot.
    ///
    /// The logical session timestamp is preserved. A direct path releases
    /// timed NAT candidates past grace. Peer selection runs independently.
    fn refresh_primary_path_diagnostics(&mut self) {
        let Some(selected_path) = self
            .primary
            .as_ref()
            .map(|slot| selected_path_from_connection(&slot.connection))
        else {
            return;
        };
        if self.connected_since.is_none() {
            self.connected_since = Some(StdInstant::now());
        }
        let connected_since = self.connected_since;
        if let Some(primary) = self.primary.as_ref() {
            self.inner.log_connection_snapshot(
                "session",
                "peer_connection_path_refreshed",
                self.peer,
                None,
                &primary.connection,
                None,
            );
        }
        self.inner.emit_connection_event(self.connection_event(
            ContactConnectionState::Connected,
            selected_path.clone(),
            connected_since,
        ));
        if selected_path.kind == SelectedPathKind::DirectIp {
            self.release_standby_for_direct_primary();
        }
    }

    /// Re-evaluates the session's selected path after a connection published a
    /// path event.
    ///
    /// iroh emits a path event on the connection that *gains* the selection; a
    /// connection that loses it publishes nothing. The event may therefore arrive
    /// from any session connection, so this refreshes the primary's diagnostics
    /// when the event belongs to it and then applies the promotion rule from the
    /// standby snapshot.
    fn on_path_changed(&mut self, connection_id: usize, selected: Option<PathId>) {
        if let Some(active) = &mut self.active
            && active.connection.stable_id() == connection_id
        {
            active.stall_window.observe_route(
                selected,
                selected_path_counters(&active.connection),
                Instant::now(),
            );
        }
        self.observe_liveness();
        let primary_id = self
            .primary
            .as_ref()
            .map(|slot| slot.connection.stable_id());
        if primary_id == Some(connection_id) && self.state == SessionState::Connected {
            self.refresh_primary_path_diagnostics();
        }
        self.promote_candidate_with_selected_path();
    }

    /// Re-evaluates path ownership, checks the in-flight delivery for a stalled
    /// path, and detects a silently lost connection.
    ///
    /// A connection can lose the selected path without closing, and losing it
    /// publishes no event. The tick therefore (1) follows the transport when a
    /// non-primary connection owns the selection, (2) treats a path that carries
    /// no acknowledged progress during a delivery as stalled, which is the only
    /// evidence available while iroh still reports the path as selected, and
    /// (3) treats a session with neither selection nor primary receive progress for longer than
    /// [`super::ChatTransportConfig::primary_path_lost_after`] as lost, so
    /// recovery is not blocked by a connection that is dead but not closed.
    async fn on_health_tick(&mut self) {
        self.reconcile_closed_primary().await;
        self.observe_liveness();
        if self.promote_candidate_with_selected_path() {
            return;
        }
        if let Some((connection_id, evidence)) = self.detect_path_stall() {
            self.retire_connection(connection_id, ConnectionRetirement::PathStalled(evidence))
                .await;
            return;
        }
        let threshold = self.inner.config.primary_path_lost_after;
        if self.state == SessionState::Connected
            && let Some(primary) = self.primary.as_ref()
            && let Some(elapsed) = primary.liveness.lost_for(Instant::now(), threshold)
        {
            self.retire_connection(
                primary.connection.stable_id(),
                ConnectionRetirement::PathLost {
                    since_ms: elapsed.as_millis(),
                },
            )
            .await;
        }
    }

    /// Sample the actual stream connection even after promotion. Otherwise a
    /// stalled exchange on the old primary would block a healthy replacement
    /// until the full delivery deadline.
    fn detect_path_stall(&mut self) -> Option<(usize, PathStallEvidence)> {
        let active = self.active.as_mut()?;
        let connection_id = active.connection.stable_id();
        let current = selected_path_counters(&active.connection);
        let now = Instant::now();
        if now >= active.command.deadline || active.command.cancellation.is_cancelled() {
            return None;
        }
        #[cfg(test)]
        let current = if self.inner.force_path_stall.load(Ordering::Acquire)
            && let (Some(baseline), Some(sample)) = (active.stall_window.baseline, current)
            && baseline.path_id == sample.path_id
        {
            Some(SelectedPathCounters {
                tx_bytes: baseline.tx_bytes + 1,
                ..baseline
            })
        } else {
            current
        };
        let evidence = active.stall_window.observe(
            current,
            now,
            self.inner.config.path_stall_after,
            self.inner
                .relay_health
                .borrow()
                .unhealthy_since(active.relay_at_attach),
        )?;
        Some((connection_id, evidence))
    }

    /// A session can have a selected route on standby. Only the primary's
    /// own decoded frames can extend its lifetime in the absence of a route.
    fn observe_liveness(&mut self) {
        let Some(primary) = self.primary.as_mut() else {
            return;
        };
        let selected = connection_has_selected_path(&primary.connection)
            || self
                .standby
                .iter()
                .any(|slot| connection_has_selected_path(&slot.connection));
        primary.liveness.observe(
            Instant::now(),
            selected,
            ReceivedFrames::read(&primary.connection),
        );
    }

    /// Promotes the retained candidate the transport has selected, if any.
    ///
    /// Multiple connections can report the same selected route. Keep a working
    /// primary and promote only if its own snapshot has no selection.
    fn promote_candidate_with_selected_path(&mut self) -> bool {
        let primary_selected = self
            .primary
            .as_ref()
            .is_some_and(|slot| connection_has_selected_path(&slot.connection));
        let candidates: Vec<CandidateSelection> = self
            .standby
            .iter()
            .map(|slot| CandidateSelection {
                connection_id: slot.connection.stable_id(),
                has_selected_path: slot.connection.close_reason().is_none()
                    && connection_has_selected_path(&slot.connection),
            })
            .collect();
        let Some(promotion) = candidate_to_promote(primary_selected, &candidates) else {
            return false;
        };
        if promotion.ambiguous {
            logging::log_warn(
                "session",
                "peer_connection_promotion_ambiguous",
                LogFields::default()
                    .peer_str(self.peer.to_string())
                    .connection(promotion.connection_id)
                    .detail("selected_candidates", promotion.selected_count.to_string()),
            );
        }
        let index = self
            .standby
            .iter()
            .position(|slot| slot.connection.stable_id() == promotion.connection_id)
            .expect("promotion candidate was drawn from the standby set");
        let candidate = self.standby.swap_remove(index);
        #[cfg(test)]
        self.inner.record_standby_cleared();
        self.promote_primary(candidate, PromotionReason::PathSelected);
        true
    }

    /// Promotes a retained candidate that iroh has not closed yet.
    ///
    /// Returns `false` when the standby set is empty or every candidate has
    /// already closed but its `ConnectionClosed` control message has not been
    /// processed yet; the caller then keeps the ordinary disconnected path.
    fn promote_live_standby(&mut self) -> bool {
        let Some(index) = self
            .standby
            .iter()
            .position(|slot| slot.connection.close_reason().is_none())
        else {
            return false;
        };
        let candidate = self.standby.remove(index);
        #[cfg(test)]
        self.inner.record_standby_cleared();
        self.promote_primary(candidate, PromotionReason::PrimaryClosed);
        true
    }

    /// Makes `candidate` the session's primary connection.
    ///
    /// Preserves the externally visible `Connected` state and the logical session
    /// timestamp. A peer redial supersedes the prior pair. Active delivery
    /// stays on its original connection.
    fn promote_primary(&mut self, mut candidate: ConnectionSlot, reason: PromotionReason) {
        let connection_id = candidate.connection.stable_id();
        let direction = candidate.origin.as_str();
        let previous = self.primary.take();
        let previous_connection_id = previous.as_ref().map(|slot| slot.connection.stable_id());
        let mut fields = LogFields::default()
            .peer_str(self.peer.to_string())
            .connection(connection_id)
            .direction(direction)
            .reason(reason.as_str());
        if let Some(previous_id) = previous_connection_id {
            fields = fields.detail("previous_connection_id", previous_id.to_string());
        }
        logging::log_event("session", "peer_connection_promoted", fields);
        self.has_connected_once = true;
        // A live primary ends the need to dial; clearing the plan also cancels a
        // retry that was scheduled before the promotion.
        self.dial.record_success();
        candidate.liveness = PathLiveness::new(&candidate.connection);
        self.primary = Some(candidate);
        if let Some(previous) = previous {
            match reason {
                PromotionReason::PeerRedial => self.allow_inbound_grace(previous),
                PromotionReason::PathSelected => self.hold_connection(previous),
                PromotionReason::PrimaryClosed => unreachable!("closed primary already removed"),
            }
        }
        if self.state == SessionState::Connected {
            self.refresh_primary_path_diagnostics();
        } else {
            self.log_state(SessionState::Connected);
        }
    }

    /// Retires a connection that is no longer trustworthy and recovers.
    ///
    /// The one chokepoint for every "this connection must not carry the next
    /// message" decision — the no-selected-path fallback, the stall detector, and
    /// a delivery whose outcome is unknown — so logging, delivery settlement,
    /// state publication, drain, and retry scheduling cannot drift apart between
    /// them.
    ///
    /// When `connection_id` is the primary, the logical session leaves
    /// `Connected`, the in-flight delivery (when it used that connection) is
    /// settled with the retirement's error, the connection is drained, and the
    /// immediate reconnect delay is scheduled rather than the escalating dial
    /// backoff: the peer was reachable moments ago, and a queued message waits for
    /// the replacement connection instead of racing a long backoff. When the
    /// connection is a retained candidate, it is released so it can never be
    /// promoted. A draining connection may still own the active delivery.
    async fn retire_connection(&mut self, connection_id: usize, retirement: ConnectionRetirement) {
        retirement.log(self.peer, connection_id);
        #[cfg(test)]
        if matches!(retirement, ConnectionRetirement::PathStalled(_)) {
            self.inner.record_path_stall_retirement();
        }
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.connection.stable_id() == connection_id)
            && let Some(active) = self.active.take()
        {
            active.abort(retirement.delivery_error()).await;
            let slot = self
                .find_slot_mut(connection_id)
                .expect("active stream owns a live slot");
            slot.active_outbound -= 1;
        }
        if let Some(primary) = self
            .primary
            .take_if(|slot| slot.connection.stable_id() == connection_id)
        {
            self.release_standby(retirement.dial_reason());
            self.log_state(SessionState::Disconnected);
            self.start_draining(primary);
            self.dial.record_failure(retirement.dial_reason());
            self.schedule_retry(true);
            self.publish_diagnostics();
        } else if let Some(index) = self
            .standby
            .iter()
            .position(|slot| slot.connection.stable_id() == connection_id)
        {
            let slot = self.standby.swap_remove(index);
            self.release_standby_slot(slot, retirement.dial_reason());
        } else if let Some(index) = self
            .draining
            .iter()
            .position(|slot| slot.connection.stable_id() == connection_id)
        {
            let slot = self.draining.swap_remove(index);
            self.start_draining(slot);
        }
    }
}

fn is_preferred(local: EndpointId, remote: EndpointId, origin: ConnectionOrigin) -> bool {
    match origin {
        ConnectionOrigin::Outbound => local < remote,
        ConnectionOrigin::Inbound { .. } => local > remote,
    }
}

/// Why a connection was retired as untrustworthy.
///
/// Each variant carries what was actually measured, so the one retirement
/// routine logs evidence rather than a summary, and the recovery it triggers is
/// identical for every cause.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConnectionRetirement {
    /// Neither path selection nor primary receive progress during the window.
    PathLost {
        /// Milliseconds since the last evidence of liveness.
        since_ms: u128,
    },
    /// The primary's selected path stopped carrying acknowledged data during a
    /// delivery.
    PathStalled(PathStallEvidence),
    /// A delivery on the connection ended with an unknown outcome.
    DeliveryOutcomeUnknown {
        /// Stable label of the delivery failure that made the outcome unknown.
        reason: &'static str,
    },
}

impl ConnectionRetirement {
    /// Emits the one warning that names why the connection was retired.
    ///
    /// Warning level because every case means a message was lost or a working
    /// connection was abandoned; the fields are the values the decision was based
    /// on, so a reader can reproduce it without the Iroh trace file.
    fn log(&self, peer: EndpointId, connection_id: usize) {
        let fields = LogFields::default()
            .peer_str(peer.to_string())
            .connection(connection_id);
        match self {
            Self::PathLost { since_ms } => logging::log_warn(
                "session",
                "session_path_lost",
                fields
                    .detail("since_ms", since_ms.to_string())
                    .reason("no_selected_path"),
            ),
            Self::PathStalled(evidence) => logging::log_warn(
                "session",
                "session_path_stalled",
                fields
                    .detail("path_id", evidence.path_id.to_string())
                    .detail("elapsed_ms", evidence.elapsed_ms.to_string())
                    .detail("udp_tx_growth", evidence.tx_growth.to_string())
                    .detail("udp_rx_growth", evidence.rx_growth.to_string())
                    .detail("lost_packets_growth", evidence.lost_growth.to_string())
                    .detail("relay_unhealthy", evidence.relay_unhealthy.to_string())
                    .reason("no_acknowledged_progress"),
            ),
            Self::DeliveryOutcomeUnknown { reason } => {
                logging::log_warn("session", "peer_connection_retired", fields.reason(*reason))
            }
        }
    }

    /// Terminal error reported to the in-flight delivery settled by this
    /// retirement.
    ///
    /// Reached for the path-loss and stall verdicts, where the delivery in flight
    /// is the victim rather than the cause. The error names the observed
    /// condition, and the delivery deadline cannot resolve the same handle again
    /// because the completion slot is taken exactly once.
    fn delivery_error(&self) -> DeliveryError {
        match self {
            Self::PathLost { .. } => DeliveryError::Transport("selected path lost".into()),
            Self::PathStalled(_) => DeliveryError::PathStalled,
            Self::DeliveryOutcomeUnknown { reason } => {
                DeliveryError::Transport(format!("connection retired: {reason}"))
            }
        }
    }

    /// Label stored as the session's most recent dial failure.
    fn dial_reason(&self) -> &'static str {
        match self {
            Self::PathLost { .. } => "selected path lost",
            Self::PathStalled(_) => "selected path stalled",
            Self::DeliveryOutcomeUnknown { reason } => reason,
        }
    }
}

/// Measured evidence behind a stalled-path verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PathStallEvidence {
    path_id: iroh::endpoint::PathId,
    /// Milliseconds the delivery had been in flight since its baseline sample.
    elapsed_ms: u128,
    /// Selected-path bytes sent since the baseline sample.
    tx_growth: u64,
    /// Selected-path bytes received since the baseline sample.
    rx_growth: u64,
    /// Selected-path packets lost since the baseline sample.
    ///
    /// Recorded for diagnosis only: the verdict rests on the byte counters, since
    /// a lossy but working relay path also loses packets.
    lost_growth: u64,
    /// Whether the home relay reported unhealthy during this connection.
    relay_unhealthy: bool,
}

/// One window per active delivery. A new selection cannot inherit another
/// path's traffic or elapsed time, even if its cumulative counters are larger.
struct PathStallWindow {
    since: Instant,
    baseline: Option<SelectedPathCounters>,
}

impl PathStallWindow {
    /// A queued selection can reveal a detour even when the current snapshot
    /// has already returned to the original path.
    fn observe_route(
        &mut self,
        selected: Option<PathId>,
        current: Option<SelectedPathCounters>,
        now: Instant,
    ) {
        let previous = self.baseline.map(|sample| sample.path_id);
        if selected.is_some_and(|id| Some(id) != previous)
            || current.map(|sample| sample.path_id) != previous
        {
            *self = Self {
                since: now,
                baseline: current,
            };
        }
    }

    fn observe(
        &mut self,
        current: Option<SelectedPathCounters>,
        now: Instant,
        required: Duration,
        relay_unhealthy: bool,
    ) -> Option<PathStallEvidence> {
        let Some((baseline, current)) = self.baseline.zip(current).filter(|(old, new)| {
            old.path_id == new.path_id
                && new.tx_bytes >= old.tx_bytes
                && new.rx_bytes >= old.rx_bytes
        }) else {
            *self = Self {
                since: now,
                baseline: current,
            };
            return None;
        };
        let elapsed = now.saturating_duration_since(self.since);
        let tx_growth = current.tx_bytes - baseline.tx_bytes;
        let rx_growth = current.rx_bytes - baseline.rx_bytes;
        // Exclude idle time before transmission and all progress through the
        // latest receive. Retransmissions alone must never postpone retirement.
        if tx_growth == 0 || rx_growth > 0 {
            *self = Self {
                since: now,
                baseline: Some(current),
            };
        }
        path_is_stalled(elapsed, required, tx_growth, rx_growth).then_some(PathStallEvidence {
            path_id: current.path_id,
            elapsed_ms: elapsed.as_millis(),
            tx_growth,
            rx_growth,
            lost_growth: current.lost_packets.saturating_sub(baseline.lost_packets),
            relay_unhealthy,
        })
    }
}

/// Decides whether the selected path has stopped carrying data.
///
/// A full window with outgoing traffic and zero incoming bytes is evidence of
/// a stall. Packet loss alone is common even on working relays. Any incoming
/// traffic counts, including unrelated packets, so an asymmetric failure can
/// still run to the delivery deadline ([`unknown_delivery_outcome`]).
#[must_use]
fn path_is_stalled(elapsed: Duration, required: Duration, tx_growth: u64, rx_growth: u64) -> bool {
    elapsed >= required && tx_growth > 0 && rx_growth == 0
}

/// Classifies a failed delivery for connection retirement.
///
/// Returns the diagnostic reason exactly for the failures whose outcome is
/// unknown, and `None` for every deterministic failure. The rule is exhaustive on
/// purpose: a new [`DeliveryError`] variant must decide here whether it leaves a
/// connection usable.
///
/// Retired: a timeout (the frame may have reached the peer, and the receipt that
/// would prove it never arrived), a transport failure (the exchange ended
/// mid-flight), and a stalled path (the local write reported success and the
/// peer's path carried nothing). The next message must not ride a connection
/// whose state is unknown, because the protocol has no deduplication and no
/// resend.
///
/// Not retired: admission and validation failures never reached a connection,
/// `Rejected` and `ProtocolViolation` are the peer's deterministic answers to
/// this message, and `ShutDown` means there is no session left to recover.
/// Retiring for any of these would turn a deterministic rejection into a re-dial
/// loop.
#[must_use]
fn unknown_delivery_outcome(error: &DeliveryError) -> Option<&'static str> {
    match error {
        DeliveryError::TimedOut => Some("delivery_timed_out"),
        DeliveryError::Transport(_) => Some("delivery_transport_failed"),
        DeliveryError::PathStalled => Some("delivery_path_stalled"),
        DeliveryError::NotAContact
        | DeliveryError::Validation(_)
        | DeliveryError::QueueFull
        | DeliveryError::ShutDown
        | DeliveryError::PeerNotConnected
        | DeliveryError::PeerConnectionPending
        | DeliveryError::Rejected(_)
        | DeliveryError::ProtocolViolation => None,
    }
}

/// Candidate connection and whether it currently owns the peer's selected path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CandidateSelection {
    connection_id: usize,
    has_selected_path: bool,
}

/// The candidate promotion rule's decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Promotion {
    connection_id: usize,
    /// Number of candidates that reported a selected path.
    selected_count: usize,
    /// Whether more than one candidate reported a selected path.
    ambiguous: bool,
}

/// Picks the candidate that must become primary when the primary owns none.
///
/// If multiple candidates report a selected path, keep their existing order
/// and flag the tie for diagnostics.
#[must_use]
fn candidate_to_promote(
    primary_has_selected_path: bool,
    candidates: &[CandidateSelection],
) -> Option<Promotion> {
    if primary_has_selected_path {
        return None;
    }
    let mut chosen = None;
    let mut selected_count = 0_usize;
    for candidate in candidates {
        if !candidate.has_selected_path {
            continue;
        }
        if chosen.is_none() {
            chosen = Some(candidate.connection_id);
        }
        selected_count += 1;
    }
    Some(Promotion {
        connection_id: chosen?,
        selected_count,
        ambiguous: selected_count > 1,
    })
}

/// Connection-wide QUIC progress. Raw UDP counters include datagrams that
/// fail decoding. Keepalives can arrive as either PING or an ACK of our PING.
#[derive(Clone, Copy)]
struct ReceivedFrames {
    acks: u64,
    path_acks: u64,
    ping: u64,
    stream: u64,
}

impl ReceivedFrames {
    fn read(connection: &Connection) -> Self {
        let frames = connection.stats().frame_rx;
        Self {
            acks: frames.acks,
            path_acks: frames.path_acks,
            ping: frames.ping,
            stream: frames.stream,
        }
    }

    fn advanced_since(self, previous: Self) -> bool {
        self.acks > previous.acks
            || self.path_acks > previous.path_acks
            || self.ping > previous.ping
            || self.stream > previous.stream
    }
}

/// After a peer changes UDP ports, a working primary can carry streams
/// without owning Iroh's selected route. This evidence only affects path
/// loss, never the displayed route, receipt validation or delivery deadline.
struct PathLiveness {
    last_progress: Instant,
    received: ReceivedFrames,
}

impl PathLiveness {
    fn new(connection: &Connection) -> Self {
        Self {
            last_progress: Instant::now(),
            received: ReceivedFrames::read(connection),
        }
    }

    fn observe(&mut self, now: Instant, selected: bool, received: ReceivedFrames) {
        if selected || received.advanced_since(self.received) {
            self.last_progress = now;
        }
        self.received = received;
    }

    fn lost_for(&self, now: Instant, threshold: Duration) -> Option<Duration> {
        let elapsed = now.saturating_duration_since(self.last_progress);
        (elapsed > threshold).then_some(elapsed)
    }
}

/// Decides the local NAT-traversal hold after excluding peer selection.
///
/// Retention exists only to let the peer that lost the primary selection run
/// iroh's NAT traversal, which needs both a relay to fall back on and direct-IP
/// transports to hole-punch over. When the primary already reports a direct path
/// the candidate is kept only for `candidate_grace`, because that snapshot may
/// belong to a connection the transport is abandoning. A primary that is not
/// direct keeps the candidate for the full `standby_hold` window.
#[must_use]
fn candidate_hold(
    plan: TransportPlan,
    primary_path: SelectedPathKind,
    candidate_grace: Duration,
    standby_hold: Duration,
) -> Option<Duration> {
    if !plan.relay || !plan.direct_ip {
        return None;
    }
    if primary_path == SelectedPathKind::DirectIp {
        Some(candidate_grace)
    } else {
        Some(standby_hold)
    }
}

fn spawn_connection_tasks(
    peer: EndpointId,
    inner: Arc<TransportInner>,
    connection: Connection,
    origin: ConnectionOrigin,
    mut stop_rx: watch::Receiver<bool>,
    control: mpsc::UnboundedSender<SessionControl>,
) {
    let connection_id = connection.stable_id();
    let accept_control = control.clone();
    let accept_inner = inner.clone();
    let accept_connection = connection.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                changed = stop_rx.changed() => {
                    if changed.is_err() || *stop_rx.borrow() {
                        break;
                    }
                }
                accepted = accept_connection.accept_bi() => {
                    match accepted {
                        Ok((send, recv)) => {
                            let Some(permit) = accept_inner.inbound_stream_handlers.clone().try_acquire_owned().ok() else {
                                logging::log_warn(
                                    "session",
                                    "inbound_stream_limit_reached",
                                    LogFields::default()
                                        .peer_str(peer.to_string())
                                        .connection(connection_id)
                                        .reason("stream_handler_budget"),
                                );
                                let stream_id = u64::from(send.id());
                                let mut stream = IrohDeliveryStream::new(send, recv);
                                stream.reset();
                                logging::log_warn(
                                    "session",
                                    "stream_reset",
                                    LogFields::default()
                                        .peer_str(peer.to_string())
                                        .connection(connection_id)
                                        .stream(stream_id)
                                        .reason("stream_handler_budget"),
                                );
                                continue;
                            };
                            logging::log_event(
                                "session",
                                "inbound_stream_accepted",
                                LogFields::default()
                                    .peer_str(peer.to_string())
                                    .connection(connection_id)
                                    .stream(u64::from(send.id()))
                                    .direction(origin.as_str()),
                            );
                            if accept_control.send(SessionControl::InboundStream { connection_id, send, recv, permit }).is_err() {
                                break;
                            }
                        }
                        Err(error) => {
                            logging::log_warn(
                                "session",
                                "accept_loop_stopped",
                                LogFields::default()
                                    .peer_str(peer.to_string())
                                    .connection(connection_id)
                                    .error(&error),
                            );
                            break;
                        }
                    }
                }
            }
        }
        let _ = accept_control.send(SessionControl::AcceptLoopStopped);
    });

    let monitor_control = control.clone();
    let monitor_connection = connection.clone();
    tokio::spawn(async move {
        let reason = monitor_connection.closed().await;
        let _ = monitor_control.send(SessionControl::ConnectionClosed {
            connection: monitor_connection,
            reason: format!("{reason:?}"),
        });
    });

    let path_control = control;
    let path_peer = peer;
    tokio::spawn(async move {
        let mut events = connection.path_events();
        while let Some(event) = events.next().await {
            // Path events are observation-only: log the transition, then ask
            // the session actor to re-read the selected-path snapshot. This
            // must not await network work, start a second dial, or touch an
            // active delivery.
            let details = path_event_details(&event);
            let mut fields = LogFields::default()
                .peer_str(path_peer.to_string())
                .connection(connection_id)
                .detail("path_event_kind", details.kind);
            if let Some(path_id) = details.path_id {
                fields = fields.detail("path_id", path_id);
            }
            if let Some(path_kind) = details.path_kind {
                fields = fields.detail("path_kind", path_kind);
            }
            if let Some(path_remote) = details.path_remote {
                fields = fields.detail("path_remote", path_remote);
            }
            if let Some(missed) = details.missed {
                fields = fields.detail("path_events_missed", missed.to_string());
            }
            logging::log_event("session", "peer_connection_path_event", fields);
            let selected = match event {
                PathEvent::Selected { id, .. } => Some(id),
                _ => None,
            };
            if path_control
                .send(SessionControl::PathChanged {
                    connection: connection.clone(),
                    selected,
                })
                .is_err()
            {
                break;
            }
        }
    });
}

/// Resolve the receipt before queueing cleanup so a subsequent connection
/// close cannot replace an already observed receipt with a transport error.
fn spawn_outbound_stream(
    peer: EndpointId,
    inner: Arc<TransportInner>,
    connection: Connection,
    command: QueuedDelivery,
    control: mpsc::UnboundedSender<SessionControl>,
) -> JoinHandle<()> {
    let connection_id = connection.stable_id();
    tokio::spawn(async move {
        let message_id = command.message_id;
        let result = run_outbound_stream(peer, inner, connection, command.clone()).await;
        let retirement = result.as_ref().err().and_then(unknown_delivery_outcome);
        finish_command(&command, result).await;
        let _ = control.send(SessionControl::OutboundFinished {
            message_id,
            connection_id,
            retirement,
        });
    })
}

/// Opens and exchanges one outbound delivery stream on an actor-selected connection.
///
/// The caller has already reserved outbound capacity and selected `connection`.
/// Opening the stream observes the queued command's absolute deadline and
/// cancellation token. Once opened, the Iroh stream halves are adapted to the
/// transport-neutral delivery policy, which owns framing, receipt validation, and
/// best-effort reset on exchange errors. This function only returns that result: it
/// never resolves a handle or changes session or connection ownership.
async fn run_outbound_stream(
    peer: EndpointId,
    inner: Arc<TransportInner>,
    connection: Connection,
    command: QueuedDelivery,
) -> Result<DeliveryReceipt, DeliveryError> {
    let connection_id = connection.stable_id();
    logging::log_event(
        "session",
        "message_delivery_started",
        LogFields::default()
            .peer_str(peer.to_string())
            .message(&command.message_id)
            .connection(connection.stable_id())
            .detail(
                "queue_wait_ms",
                Instant::now()
                    .saturating_duration_since(command.queued_at)
                    .as_millis()
                    .to_string(),
            ),
    );
    #[cfg(test)]
    if inner.force_path_stall.load(Ordering::Acquire) {
        // A loopback path cannot be black-holed, and its deliveries complete in
        // microseconds, so the detector could never see one in flight. While the
        // test seam is set the exchange parks here instead: the local write path
        // stays open, the peer never answers, and only the session's retirement of
        // the connection ends the wait by aborting this task. This is compiled out
        // of production builds.
        std::future::pending::<()>().await;
    }
    let (send, recv) = match with_deadline(
        command.deadline,
        connection.open_bi(),
        command.cancellation.as_ref(),
    )
    .await
    {
        Ok(Ok(streams)) => streams,
        Ok(Err(error)) => return Err(DeliveryError::Transport(error.to_string())),
        Err(error) => return Err(error),
    };
    let stream_id = u64::from(send.id());
    let message_id = command.message_id;
    let deadline = command.deadline;
    let cancellation = Arc::clone(&command.cancellation);
    let envelope = command.envelope;
    let mut stream = IrohDeliveryStream::new(send, recv);
    let result = outbound_exchange(
        &mut stream,
        envelope,
        deadline,
        cancellation.as_ref(),
        |stage| {
            log_delivery_stage(
                &inner,
                peer,
                &connection,
                Some(&message_id),
                Some(stream_id),
                stage,
            );
        },
    )
    .await;
    if let Err(error) = &result {
        log_stream_reset(peer, connection_id, Some(&message_id), stream_id, error);
    }
    result
}

/// Emits delivery-exchange diagnostics without transferring session ownership.
///
/// `stream_id` is captured before adapting the Iroh halves, so every emitted
/// snapshot preserves the peer, message, connection, stream, and selected-path
/// fields used by existing session observability. `message_id` remains optional
/// because malformed inbound bytes never yield a validated identifier and must not
/// be represented by a fabricated value.
fn log_delivery_stage(
    inner: &TransportInner,
    peer: EndpointId,
    connection: &Connection,
    message_id: Option<&MessageId>,
    stream_id: Option<u64>,
    stage: DeliveryStage,
) {
    let event = match stage {
        DeliveryStage::StreamOpened => "stream_opened",
        DeliveryStage::TextFrameWritten => "text_frame_written",
        DeliveryStage::TextFrameReceived { .. } => "text_frame_received",
        DeliveryStage::ReceiptReceived => "receipt_received",
        DeliveryStage::ReceiptWritten => "receipt_write_finished",
    };
    inner.log_connection_snapshot("session", event, peer, message_id, connection, stream_id);
}

/// Runs one inbound delivery exchange on an already-accepted Iroh stream.
///
/// The connection task has called `accept_bi` exactly once before transferring
/// ownership of its halves here. This function adapts those halves for
/// [`inbound_exchange`], supplies the current allowlist callback immediately
/// before publication, and records exchange-level diagnostics. Delivery policy
/// resets failures itself, so this function only logs its error and never resets
/// the Iroh stream a second time. A successful rejection is normal completion and
/// leaves the connection available for future streams.
async fn handle_inbound_stream(
    peer: EndpointId,
    grant: Grant,
    inner: Arc<TransportInner>,
    connection: Connection,
    connection_id: usize,
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
) {
    let mut stream = IrohDeliveryStream::new(send, recv);
    let stream_id = stream.stream_id();
    let cancellation = DeliveryCancellation::new();
    let mut message_id = None;
    let result = inbound_exchange(
        &mut stream,
        PeerId::from_canonical(peer.to_string()),
        &inner.incoming_tx,
        Instant::now() + INBOUND_STREAM_TIMEOUT,
        &cancellation,
        || async {
            inner
                .contacts
                .authorise(peer, grant)
                .await
                .map(|guard| (grant, guard))
        },
        |stage| {
            if let DeliveryStage::TextFrameReceived {
                message_id: decoded_message_id,
            } = stage
            {
                message_id = Some(decoded_message_id);
            }
            log_delivery_stage(
                &inner,
                peer,
                &connection,
                message_id.as_ref(),
                Some(stream_id),
                stage,
            );
        },
    )
    .await;
    if let Err(error) = result {
        log_stream_reset(peer, connection_id, message_id.as_ref(), stream_id, error);
    }
}

async fn finish_command(command: &QueuedDelivery, result: Result<DeliveryReceipt, DeliveryError>) {
    if command.cancellation.cancel() {
        resolve_once(&command.completion, result).await;
    }
}

/// Records a failed delivery exchange after delivery policy reset its stream.
///
/// The delivery layer has already issued its idempotent reset before returning the
/// error. This helper deliberately performs no Iroh operation, preserving the
/// warning event without risking a second reset or changing connection ownership.
/// `message_id` is absent when the failing inbound bytes could not be decoded into
/// a valid text frame.
fn log_stream_reset(
    peer: EndpointId,
    connection_id: usize,
    message_id: Option<&MessageId>,
    stream_id: u64,
    reason: impl std::fmt::Display,
) {
    let mut fields = LogFields::default()
        .peer_str(peer.to_string())
        .connection(connection_id)
        .stream(stream_id)
        .reason(reason.to_string());
    if let Some(message_id) = message_id {
        fields = fields.message(message_id);
    }
    logging::log_warn("session", "stream_reset", fields);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive the actor directly so the close monitor cannot win the race with
    /// either the release timer or the next queued delivery.
    #[tokio::test]
    async fn closed_primary_precedes_timed_release_and_queued_dispatch() {
        use crate::network::chat::{
            CHAT_ALPN, ChatTransport, tests::direct_loopback_endpoint_addr,
        };
        use crate::network::identity::peer_id_from_secret;
        use crate::protocol::ChatFrame;

        let secret = iroh::SecretKey::from_bytes(&[165; 32]);
        let remote = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
            .secret_key(secret.clone())
            .alpns(vec![CHAT_ALPN.to_vec()])
            .relay_mode(iroh::RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .bind()
            .await
            .unwrap();
        let (transport, _, _, _events) = ChatTransport::start_with_config(
            iroh::SecretKey::from_bytes(&[166; 32]),
            [],
            Default::default(),
            Vec::new(),
        )
        .await
        .unwrap();
        let inner = transport.inner();
        inner
            .contacts
            .replace([(
                peer_id_from_secret(&secret),
                crate::network::chat::tests::grant(),
            )])
            .await
            .unwrap();
        transport.set_force_standby_retention(true);
        let (control, control_rx) = mpsc::unbounded_channel();
        let mut actor = SessionActor::new(
            remote.id(),
            crate::network::chat::tests::grant(),
            inner.clone(),
            mpsc::channel(1).1,
            control_rx,
            control,
            None,
            Arc::new(AtomicUsize::new(1)),
            watch::channel(ContactConnectionState::NotConnected).0,
            false,
        );
        let addr = direct_loopback_endpoint_addr(&remote).await;
        let connect = || async {
            tokio::join!(inner.endpoint.connect(addr.clone(), CHAT_ALPN), async {
                remote.accept().await.unwrap().await.unwrap()
            })
        };
        let (first, _peer1) = connect().await;
        let (second, _peer2) = connect().await;
        for connection in [first.unwrap(), second.unwrap()] {
            actor
                .attach_connection(connection, ConnectionOrigin::Outbound)
                .await;
        }
        let standby = actor.standby.first_mut().unwrap();
        standby.hold_until = Some(Instant::now());
        let replacement = standby.attached;
        actor
            .primary
            .as_ref()
            .unwrap()
            .connection
            .close(0u32.into(), b"before timer");
        actor.release_expired_standby().await;
        assert_eq!(actor.primary.as_ref().unwrap().attached, replacement);
        assert_eq!(actor.dial.failures, 0);

        let (third, _peer3) = connect().await;
        let duplicate = third.unwrap();
        actor
            .attach_connection(duplicate.clone(), ConnectionOrigin::Outbound)
            .await;
        duplicate.close(0u32.into(), b"lost duplicate");
        let message_id = MessageId::new([1; 16]);
        let deadline = Instant::now() + Duration::from_secs(5);
        let (tx, rx) = tokio::sync::oneshot::channel();
        actor.queue.push_back(QueuedDelivery {
            envelope: WireEnvelope::new(ChatFrame::text(message_id, 1, "queued").unwrap()),
            message_id,
            completion: Arc::new(Mutex::new(Some(tx))),
            cancellation: Arc::new(DeliveryCancellation::new()),
            deadline,
            queued_at: Instant::now(),
        });
        actor
            .primary
            .as_ref()
            .unwrap()
            .connection
            .close(0u32.into(), b"before dispatch");
        actor.start_next_if_possible().await;
        assert!(actor.active.is_none());
        assert_eq!(actor.queue.front().unwrap().deadline, deadline);
        assert_eq!(actor.queued.load(Ordering::Acquire), 1);
        assert_eq!(actor.dial.failures, 1);
        let DialWork::Scheduled(retry) = actor.dial.work else {
            panic!("primary loss must schedule recovery");
        };
        actor
            .connection_closed(duplicate, "lost duplicate".into())
            .await;
        assert_eq!(actor.dial.failures, 1);
        assert!(matches!(actor.dial.work, DialWork::Scheduled(at) if at == retry));
        inner
            .contacts
            .replace([(
                peer_id_from_secret(&secret),
                crate::network::chat::tests::permission(1, 2),
            )])
            .await
            .unwrap();
        actor.start_next_if_possible().await;
        assert!(actor.queue.is_empty());
        assert!(matches!(rx.await.unwrap(), Err(DeliveryError::NotAContact)));
        actor.finish_shutdown(DeliveryError::ShutDown).await;
        transport.shutdown().await.unwrap();
        remote.close().await;
    }

    /// Retention must be off wherever a direct path is impossible, and the hold
    /// window must follow whether the primary is already direct.
    #[test]
    fn candidate_hold_covers_every_mode_and_primary_path_kind() {
        let grace = Duration::from_millis(10);
        let hold = Duration::from_millis(60);
        for kind in [
            SelectedPathKind::DirectIp,
            SelectedPathKind::Relay,
            SelectedPathKind::Custom,
            SelectedPathKind::Unknown,
        ] {
            for (mode, retains) in [
                (IrohPathMode::Auto, true),
                (IrohPathMode::RelayOnly, false),
                (IrohPathMode::DirectOnly, false),
            ] {
                let result = candidate_hold(mode.transport_plan(), kind, grace, hold);
                let expected = if !retains {
                    None
                } else if kind == SelectedPathKind::DirectIp {
                    Some(grace)
                } else {
                    Some(hold)
                };
                assert_eq!(result, expected, "{mode:?} primary={kind:?}");
            }
        }
    }

    /// The primary keeps a selected route even when a candidate reports it
    /// too. Only a tie among eligible replacements is ambiguous.
    #[test]
    fn candidate_promotion_follows_the_transports_selected_path() {
        let candidates = |selected: &[usize]| -> Vec<CandidateSelection> {
            [10_usize, 11, 12]
                .into_iter()
                .map(|connection_id| CandidateSelection {
                    connection_id,
                    has_selected_path: selected.contains(&connection_id),
                })
                .collect()
        };

        assert_eq!(candidate_to_promote(true, &candidates(&[10])), None);
        assert_eq!(candidate_to_promote(false, &candidates(&[])), None);
        assert_eq!(
            candidate_to_promote(false, &candidates(&[11])),
            Some(Promotion {
                connection_id: 11,
                selected_count: 1,
                ambiguous: false,
            })
        );
        assert_eq!(
            candidate_to_promote(false, &candidates(&[12, 10])),
            Some(Promotion {
                connection_id: 10,
                selected_count: 2,
                ambiguous: true,
            })
        );
    }

    #[test]
    fn path_loss_requires_both_missing_selection_and_no_primary_progress() {
        let start = Instant::now();
        let threshold = Duration::from_millis(200);
        let baseline = ReceivedFrames {
            acks: 3,
            path_acks: 4,
            ping: 5,
            stream: 6,
        };
        for update in [
            ReceivedFrames {
                ping: 6,
                ..baseline
            },
            ReceivedFrames {
                acks: 4,
                ..baseline
            },
            ReceivedFrames {
                path_acks: 5,
                ..baseline
            },
            ReceivedFrames {
                stream: 7,
                ..baseline
            },
        ] {
            let mut health = PathLiveness {
                last_progress: start,
                received: baseline,
            };
            let active = start + threshold;
            health.observe(active, false, update);
            assert_eq!(health.lost_for(active + threshold, threshold), None);
            let expired = threshold + Duration::from_millis(1);
            health.observe(active + expired, false, update);
            assert_eq!(health.lost_for(active + expired, threshold), Some(expired));
            health.observe(active + expired, true, update);
            assert_eq!(health.lost_for(active + expired, threshold), None);
        }
    }

    /// Backoff must grow geometrically per consecutive failure and cap out.
    ///
    /// Runs against the shipped [`DialRetryPolicy::default`] so a change to the
    /// production schedule fails here instead of only in the field.
    #[test]
    fn dial_backoff_doubles_then_saturates_at_the_cap() {
        let policy = DialRetryPolicy::default();
        let expected = [1_u64, 2, 4, 8, 16, 30, 30, 30];
        for (index, seconds) in expected.into_iter().enumerate() {
            let failures = u32::try_from(index + 1).expect("small index");
            assert_eq!(
                dial_backoff_base(policy, failures),
                Duration::from_secs(seconds),
                "failures={failures}"
            );
        }
        // A zero failure count is treated as the first failure, so callers can
        // never skip the initial delay by under-counting.
        assert_eq!(dial_backoff_base(policy, 0), policy.initial_backoff);
    }

    /// Applied jitter must stay inside the documented percentage band.
    #[test]
    fn jitter_stays_within_the_documented_band() {
        let base = Duration::from_secs(10);
        for _ in 0..200 {
            let applied = jitter(base);
            assert!(applied >= Duration::from_secs(8), "{applied:?}");
            assert!(applied <= Duration::from_secs(12), "{applied:?}");
        }
        assert_eq!(jitter(Duration::ZERO), Duration::ZERO);
    }

    #[tokio::test]
    async fn successful_attachment_cancels_backoff_but_preserves_a_running_dial() {
        let mut plan = DialPlan::new();
        plan.record_failure("boom");
        assert_eq!(plan.failures, 1);
        assert_eq!(plan.last_error, Some("boom"));

        let scheduled = Instant::now() + Duration::from_millis(50);
        plan.work = DialWork::Scheduled(scheduled);
        assert_eq!(plan.next_at(), Some(scheduled));

        plan.record_success();
        assert_eq!(plan.failures, 0);
        assert!(matches!(plan.work, DialWork::Idle));
        assert!(plan.last_error.is_none());

        plan.work = DialWork::InFlight(Box::pin(async { Err(DialError::TimedOut) }));
        plan.record_success();
        assert!(matches!(plan.work, DialWork::InFlight(_)));
        assert!(matches!(
            plan.next_event().await,
            SessionControl::DialFinished {
                result: Err(DialError::TimedOut)
            }
        ));
        assert!(matches!(plan.work, DialWork::Idle));
    }

    /// A plan that may use a relay must get the longer budget, and a plan without
    /// relays must keep the short one.
    #[test]
    fn dial_budget_follows_the_transport_plan() {
        let config = super::super::ChatTransportConfig {
            dial_timeout: Duration::from_secs(7),
            relay_dial_timeout: Duration::from_secs(70),
            ..Default::default()
        };
        assert_eq!(dial_timeout_for(false, config), Duration::from_secs(7));
        assert_eq!(dial_timeout_for(true, config), Duration::from_secs(70));

        // The shipped defaults must be the constants, with the relay budget the
        // longer one, so a configured relay handshake is never cut short by the
        // direct budget.
        let shipped = super::super::ChatTransportConfig::default();
        assert_eq!(dial_timeout_for(false, shipped), shipped.dial_timeout);
        assert_eq!(dial_timeout_for(true, shipped), shipped.relay_dial_timeout);
        assert!(shipped.relay_dial_timeout > shipped.dial_timeout);
    }

    fn counters(path_id: u32, tx_bytes: u64, rx_bytes: u64) -> SelectedPathCounters {
        SelectedPathCounters {
            path_id: path_id.into(),
            rtt: Duration::ZERO,
            tx_bytes,
            rx_bytes,
            tx_datagrams: 0,
            rx_datagrams: 0,
            lost_packets: 0,
        }
    }

    #[test]
    fn queued_selection_detour_resets_only_the_affected_stall_window() {
        let start = Instant::now();
        let required = Duration::from_secs(10);
        let mut window = PathStallWindow {
            since: start,
            baseline: Some(counters(0, 0, 0)),
        };
        let returned = start + required / 2;
        window.observe_route(Some(1u32.into()), Some(counters(0, 5, 0)), returned);
        window.observe_route(Some(0u32.into()), Some(counters(0, 6, 0)), start + required);
        assert_eq!(window.since, returned);
        let sample = Some(counters(0, 6, 0));
        assert!(
            window
                .observe(sample, start + required, required, false)
                .is_none()
        );
        assert!(
            window
                .observe(sample, returned + required, required, false)
                .is_some()
        );
    }

    #[test]
    fn stall_window_restarts_on_receive_but_not_retransmission() {
        let start = Instant::now();
        let required = Duration::from_secs(10);
        let mut window = PathStallWindow {
            since: start,
            baseline: Some(counters(0, 0, 0)),
        };
        let mut sample = |seconds, tx| {
            window.observe(
                Some(counters(0, tx, 1)),
                start + Duration::from_secs(seconds),
                required,
                false,
            )
        };
        assert!(sample(2, 100).is_none());
        assert!(sample(10, 200).is_none());
        assert!(sample(11, 300).is_none());
        let evidence = sample(12, 300).expect("ten seconds without a response");
        assert_eq!(evidence.elapsed_ms, required.as_millis());
        assert_eq!(evidence.tx_growth, 200);
        assert_eq!(evidence.rx_growth, 0);
    }

    #[test]
    fn stall_window_never_compares_different_paths_or_spans_selection_gaps() {
        let start = Instant::now();
        let required = Duration::from_secs(10);
        let mut window = PathStallWindow {
            since: start,
            baseline: Some(counters(0, 100, 30)),
        };
        let mut sample = |seconds, current| {
            window.observe(
                current,
                start + Duration::from_secs(seconds),
                required,
                false,
            )
        };
        assert!(sample(10, Some(counters(1, 200, 30))).is_none());
        assert!(sample(19, Some(counters(1, 250, 30))).is_none());
        assert!(sample(20, None).is_none());
        assert!(sample(21, Some(counters(1, 300, 30))).is_none());
        assert!(sample(30, Some(counters(1, 400, 30))).is_none());
        let evidence = sample(31, Some(counters(1, 400, 30))).expect("new window elapsed");
        assert_eq!(evidence.tx_growth, 100);
        assert_eq!(evidence.path_id, 1u32.into());
    }

    #[test]
    fn stall_window_excludes_time_before_selection_and_idle_time() {
        let start = Instant::now();
        let required = Duration::from_secs(10);
        let mut window = PathStallWindow {
            since: start,
            baseline: None,
        };
        let mut sample = |seconds, tx| {
            window.observe(
                Some(counters(0, tx, 20)),
                start + Duration::from_secs(seconds),
                required,
                false,
            )
        };
        assert!(sample(5, 100).is_none());
        assert!(sample(14, 100).is_none());
        assert!(sample(15, 110).is_none());
        assert!(sample(23, 110).is_none());
        assert_eq!(sample(24, 110).expect("no reply").tx_growth, 10);
    }

    /// The stall verdict must fire only on evidence, and never for a slow path
    /// that is still carrying acknowledgements.
    #[test]
    fn path_stall_truth_table() {
        let required = Duration::from_millis(200);
        let early = Duration::from_millis(199);
        let due = Duration::from_millis(200);

        for (tx, rx) in [(0, 0), (4096, 0), (0, 4096), (4096, 4096)] {
            assert!(
                !path_is_stalled(early, required, tx, rx),
                "nothing may be stalled before the window: tx={tx} rx={rx}"
            );
        }
        // Stalled by traffic that produced no acknowledged progress.
        assert!(path_is_stalled(due, required, 4096, 0));
        // A slow but working path is never stalled: one received byte, including
        // an acknowledgement, clears the only fact the verdict rests on.
        assert!(!path_is_stalled(due, required, 4096, 1));
        // No traffic at all is not evidence: nothing can be attributed to the
        // path, so the no-selected-path fallback handles that case instead.
        assert!(!path_is_stalled(due, required, 0, 0));
    }

    /// Retirement follows a fixed, exhaustive rule over the delivery errors.
    #[test]
    fn only_unknown_delivery_outcomes_retire_the_connection() {
        assert_eq!(
            unknown_delivery_outcome(&DeliveryError::TimedOut),
            Some("delivery_timed_out")
        );
        assert_eq!(
            unknown_delivery_outcome(&DeliveryError::Transport("reset".to_owned())),
            Some("delivery_transport_failed")
        );
        assert_eq!(
            unknown_delivery_outcome(&DeliveryError::PathStalled),
            Some("delivery_path_stalled")
        );
        for deterministic in [
            DeliveryError::NotAContact,
            DeliveryError::PeerConnectionPending,
            DeliveryError::PeerNotConnected,
            DeliveryError::QueueFull,
            DeliveryError::ShutDown,
            DeliveryError::ProtocolViolation,
            DeliveryError::Rejected(super::super::RejectionCode::UnknownContact),
            DeliveryError::Validation(crate::protocol::ValidationError::TextTooLarge),
        ] {
            assert_eq!(
                unknown_delivery_outcome(&deterministic),
                None,
                "{deterministic:?} must not retire a connection"
            );
        }
    }
}
