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
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant as StdInstant},
};

use iroh::{EndpointId, endpoint::Connection};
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
use super::path_diagnostics::{path_event_details, selected_path_from_connection};
use super::transport::TransportInner;
use super::{
    CompletionSlot, DeliveryCancellation, DeliveryError, DeliveryReceipt, DialRetryPolicy,
    INBOUND_STREAM_TIMEOUT, MAX_STANDBY_CONNECTIONS_PER_PEER, OUTGOING_QUEUE_CAPACITY,
    PeerConnectionEvent, TransportPlan, resolve_once,
};
use crate::domain::{
    connection::{ContactConnectionState, SelectedPath, SelectedPathKind},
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
    Inbound,
    Outbound,
}

impl ConnectionOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Inbound => "inbound",
            Self::Outbound => "outbound",
        }
    }
}

struct ConnectionSlot {
    connection: Connection,
    origin: ConnectionOrigin,
    stop_accept: watch::Sender<bool>,
    active_handlers: usize,
    active_outbound: usize,
    /// Deadline of the direct-path retention window.
    ///
    /// `Some` only while the slot is a standby candidate rather than the primary
    /// or a draining connection. See [`SessionActor::hold_connection`].
    hold_until: Option<Instant>,
}

struct ActiveDelivery {
    command: QueuedDelivery,
    connection_id: Option<usize>,
    task: Option<JoinHandle<()>>,
}

enum SessionControl {
    Attach {
        connection: Connection,
        origin: ConnectionOrigin,
    },
    DialFinished {
        result: Result<Connection, String>,
    },
    ConnectionClosed {
        connection_id: usize,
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
        result: Result<DeliveryReceipt, DeliveryError>,
    },
    PathChanged {
        connection_id: usize,
    },
    Shutdown(DeliveryError),
    StartOutboundDial,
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
        let reserved = self
            .queued
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < OUTGOING_QUEUE_CAPACITY).then_some(current + 1)
            })
            .is_ok();
        if !reserved {
            return Err(DeliveryError::QueueFull);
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
    pub(super) fn attach_inbound(&self, connection: Connection) {
        let _ = self.control.send(SessionControl::Attach {
            connection,
            origin: ConnectionOrigin::Inbound,
        });
    }

    /// Requests an immediate outbound dial attempt for a session without a primary.
    ///
    /// This is the explicit user-facing recovery action. Unlike a scheduled retry
    /// it clears the accumulated failure count, so the next failure restarts the
    /// backoff from its initial delay. The actor ignores the request while an
    /// attempt is already in flight, while shutting down, or while a primary
    /// connection exists. The method is fire-and-forget; dial outcomes appear
    /// through normal state diagnostics and delivery results.
    pub(super) fn request_outbound_dial(&self) {
        let _ = self.control.send(SessionControl::StartOutboundDial);
    }

    /// Shuts down the actor and waits for all session-owned work to finish.
    ///
    /// `reason` is cloned into every active or queued delivery that must be
    /// completed during termination. The first caller consumes and awaits the
    /// join handle; concurrent or later callers only send the idempotent shutdown
    /// control message. Connection closure and completion publication are actor
    /// side effects, while this method itself reports no error.
    pub(super) async fn shutdown(&self, reason: DeliveryError) {
        let _ = self.control.send(SessionControl::Shutdown(reason));
        if let Some(join) = self.join.lock().await.take() {
            let _ = join.await;
        }
    }
}

/// Outbound dial scheduling and diagnostics for one contact session.
///
/// The actor owns exactly one plan. It replaces the previous one-shot
/// `dial_attempted` flag: a failed attempt now schedules a bounded retry rather
/// than ending the session's connection attempts.
///
/// Invariants:
///
/// - [`Self::in_flight`] is `true` only while a spawned dial task is running, so
///   at most one outbound dial exists per peer session.
/// - [`Self::next_at`] is `Some` only when no attempt is in flight and another
///   attempt is scheduled. Setting one clears the other.
/// - [`Self::failures`] counts consecutive failures *since the last successful
///   connection* and resets on success, so a long-lived session does not inherit
///   an escalated backoff after a later transient loss.
#[derive(Debug)]
struct DialPlan {
    /// Whether a dial attempt is currently running.
    in_flight: bool,
    /// Consecutive failed attempts since the last successful connection.
    failures: u32,
    /// Absolute time of the next scheduled attempt, when none is in flight.
    next_at: Option<Instant>,
    /// Most recent dial failure, retained for diagnostics only.
    last_error: Option<String>,
}

impl DialPlan {
    /// Creates a plan with no attempt in flight and nothing scheduled.
    fn new() -> Self {
        Self {
            in_flight: false,
            failures: 0,
            next_at: None,
            last_error: None,
        }
    }

    /// Marks the plan as having an attempt in flight and cancels any schedule.
    fn start_attempt(&mut self) {
        self.in_flight = true;
        self.next_at = None;
    }

    /// Schedules the next attempt at `at` and clears the in-flight flag.
    fn schedule_at(&mut self, at: Instant) {
        self.in_flight = false;
        self.next_at = Some(at);
    }

    /// Records a failed attempt: increments the failure count and stores the
    /// error text, leaving scheduling to the caller.
    fn record_failure(&mut self, error: String) {
        self.in_flight = false;
        self.failures = self.failures.saturating_add(1);
        self.last_error = Some(error);
    }

    /// Records a successful connection and returns the session to a clean state
    /// with no pending attempt.
    fn record_success(&mut self) {
        self.in_flight = false;
        self.failures = 0;
        self.next_at = None;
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

/// Spawns the readiness wait and one bounded dial attempt for `peer`.
///
/// The task first waits, bounded by [`DialRetryPolicy::transport_ready_timeout`],
/// for at least one home relay when `wait_for_relay` is set. `Endpoint::bind`
/// returns before Iroh has selected a relay, so dialing immediately after bind
/// competes with relay selection; the wait removes that race for the first
/// attempt of a session. The wait is skipped when the transport mode has no
/// relays, because Iroh's readiness future would then never complete.
///
/// The dial itself then receives a fresh [`ChatTransportConfig::dial_timeout`]
/// budget so relay readiness cannot consume the handshake budget. The task never
/// touches session state; it reports exactly one [`SessionControl::DialFinished`].
async fn run_dial_attempt(
    inner: Arc<TransportInner>,
    peer: EndpointId,
    wait_for_relay: bool,
    control: mpsc::UnboundedSender<SessionControl>,
) {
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
    let deadline = Instant::now() + inner.config.dial_timeout;
    let result = inner.connect_for(peer, deadline).await;
    let _ = control.send(SessionControl::DialFinished { result });
}

struct SessionActor {
    peer: EndpointId,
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
    /// Non-preferred connections retained as direct-path candidates.
    ///
    /// Iroh starts NAT traversal only from a client-side connection, so a session
    /// that closed its losing connection immediately left one of the two peers
    /// unable to attempt a direct path at all. A standby slot keeps its accept
    /// loop running and carries no primary traffic; it is released on the first
    /// of: a direct path being selected, the hold window expiring, displacement by
    /// a newer candidate, the session shutting down, or the connection closing.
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
}

impl SessionActor {
    #[allow(clippy::too_many_arguments)]
    fn new(
        peer: EndpointId,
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
        }
    }

    async fn run(&mut self) {
        if self.start_outbound {
            self.begin_dial();
        }
        loop {
            if self.stopping {
                break;
            }
            self.start_next_if_possible().await;
            let scheduled = self.dial.next_at;
            let standby_at = self.next_standby_deadline();
            tokio::select! {
                biased;
                control = self.control_rx.recv() => {
                    match control {
                        Some(control) => self.handle_control(control).await,
                        None => self.stopping = true,
                    }
                }
                delivery = self.rx.recv(), if !self.stopping => {
                    match delivery {
                        Some(delivery) => self.queue.push_back(delivery),
                        None => self.stopping = true,
                    }
                }
                // Recovery timer: fires only while an attempt is scheduled. The
                // deadline is re-read every iteration, so any control message
                // that reschedules or cancels recovery takes effect immediately.
                _ = wait_until(scheduled) => {
                    self.begin_dial();
                }
                // Standby timer: fires only while a retained direct-path
                // candidate has a hold deadline. Like the recovery deadline, it
                // is re-read every iteration.
                _ = wait_until(standby_at) => {
                    self.release_expired_standby();
                }
            }
        }
        self.finish_shutdown(DeliveryError::ShutDown).await;
    }

    async fn handle_control(&mut self, control: SessionControl) {
        match control {
            SessionControl::Attach { connection, origin } => {
                if self.stopping {
                    connection.close(0u32.into(), b"session closing");
                } else {
                    self.attach_connection(connection, origin).await;
                    self.start_pending_delivery();
                }
            }
            SessionControl::DialFinished { result } => {
                match result {
                    Ok(connection) => {
                        self.dial.record_success();
                        self.has_connected_once = true;
                        self.attach_connection(connection, ConnectionOrigin::Outbound)
                            .await;
                        self.start_pending_delivery();
                    }
                    Err(error) => {
                        self.dial.record_failure(error.clone());
                        logging::log_warn(
                            "session",
                            if error == "connection dial timed out" {
                                "connection_dial_timed_out"
                            } else {
                                "connection_dial_finished"
                            },
                            LogFields::default()
                                .peer_str(self.peer.to_string())
                                .reason(error)
                                .status("error"),
                        );
                        // Schedule before publishing so the state-change update
                        // already carries the retry deadline, and so an
                        // unchanged state needs only the explicit refresh below.
                        self.schedule_retry(false);
                        let published =
                            self.primary.is_none() && self.log_state(SessionState::Disconnected);
                        if self
                            .active
                            .as_ref()
                            .is_some_and(|active| active.connection_id.is_none())
                            && let Some(active) = self.active.take()
                        {
                            force_finish_command(
                                &active.command,
                                Err(DeliveryError::PeerNotConnected),
                            )
                            .await;
                        }
                        if !published {
                            self.publish_diagnostics();
                        }
                    }
                }
            }
            SessionControl::ConnectionClosed {
                connection_id,
                reason,
            } => {
                self.connection_closed(connection_id, reason).await;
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
                    let peer = self.peer;
                    let inner = self.inner.clone();
                    let control = self.control.clone();
                    let connection = self
                        .find_slot_mut(connection_id)
                        .map(|slot| slot.connection.clone());
                    tokio::spawn(async move {
                        if let Some(connection) = connection {
                            handle_inbound_stream(
                                peer,
                                inner,
                                connection,
                                connection_id,
                                send,
                                recv,
                            )
                            .await;
                        } else {
                            let mut stream = IrohDeliveryStream::new(send, recv);
                            stream.reset();
                        }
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
                result,
            } => {
                if let Some(slot) = self.find_slot_mut(connection_id) {
                    slot.active_outbound = slot.active_outbound.saturating_sub(1);
                }
                let matches_active = self.active.as_ref().is_some_and(|active| {
                    active.command.message_id == message_id
                        && active.connection_id == Some(connection_id)
                });
                if matches_active && let Some(active) = self.active.take() {
                    finish_command(&active.command, result).await;
                }
                self.close_draining_finished();
            }
            SessionControl::PathChanged { connection_id } => {
                self.refresh_selected_path(connection_id);
            }
            SessionControl::Shutdown(reason) => {
                self.stopping = true;
                self.finish_shutdown(reason).await;
            }
            SessionControl::StartOutboundDial => {
                if self.primary.is_none() {
                    // An explicit request represents deliberate user intent, so
                    // it clears the escalated backoff and attempts immediately
                    // instead of waiting for the scheduled deadline.
                    self.dial.failures = 0;
                    self.begin_dial();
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
            if !self.inner.contacts.contains(&self.peer).await {
                self.release_queued_slot();
                finish_command(&command, Err(DeliveryError::NotAContact)).await;
                continue;
            }
            if Instant::now() >= command.deadline {
                self.release_queued_slot();
                finish_command(&command, Err(DeliveryError::TimedOut)).await;
                continue;
            }
            let Some(primary) = self.primary.as_ref() else {
                self.release_queued_slot();
                finish_command(&command, Err(DeliveryError::PeerNotConnected)).await;
                continue;
            };
            let connection = primary.connection.clone();
            self.release_queued_slot();
            self.active = Some(self.spawn_active_delivery(command, connection));
            return;
        }
    }

    fn spawn_active_delivery(
        &mut self,
        command: QueuedDelivery,
        connection: Connection,
    ) -> ActiveDelivery {
        let connection_id = connection.stable_id();
        if let Some(primary) = self.primary.as_mut()
            && primary.connection.stable_id() == connection_id
        {
            primary.active_outbound += 1;
        }
        let task = spawn_outbound_stream(
            self.peer,
            self.inner.clone(),
            connection,
            command.clone(),
            self.control.clone(),
        );
        ActiveDelivery {
            command,
            connection_id: Some(connection_id),
            task: Some(task),
        }
    }

    fn start_pending_delivery(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        if active.connection_id.is_some() {
            self.active = Some(active);
            return;
        }
        if active.command.cancellation.is_cancelled() || Instant::now() >= active.command.deadline {
            return;
        }
        let Some(primary) = self.primary.as_ref() else {
            self.active = Some(active);
            return;
        };
        self.active = Some(self.spawn_active_delivery(active.command, primary.connection.clone()));
    }

    /// Starts exactly one bounded outbound attempt when the session can use one.
    ///
    /// The request is ignored while an attempt is already in flight, while the
    /// session is shutting down, or while a primary connection exists. The
    /// attempt itself runs on a spawned task so the actor stays responsive to
    /// inbound attachments and shutdown; its outcome arrives as
    /// [`SessionControl::DialFinished`].
    ///
    /// The bounded relay-readiness wait applies only before this session's first
    /// successful connection, where Iroh may not have selected a relay yet.
    fn begin_dial(&mut self) {
        if self.dial.in_flight || self.stopping || self.primary.is_some() {
            // Clear a deadline that fired while recovery is no longer
            // actionable, so the timer branch cannot spin on a past deadline.
            self.dial.next_at = None;
            return;
        }
        let wait_for_relay = !self.has_connected_once && self.inner.relay_transports_enabled();
        self.dial.start_attempt();
        if !self.log_state(SessionState::Connecting) {
            // The coarse state did not change, but the attempt bookkeeping did.
            self.publish_diagnostics();
        }
        let inner = self.inner.clone();
        let peer = self.peer;
        let control = self.control.clone();
        tokio::spawn(run_dial_attempt(inner, peer, wait_for_relay, control));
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
            self.dial.next_at = None;
            return;
        }
        let policy = self.inner.config.retry;
        let delay = if after_loss {
            jitter(policy.reconnect_delay)
        } else {
            dial_backoff(policy, self.dial.failures)
        };
        self.dial.schedule_at(Instant::now() + delay);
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
            origin,
            stop_accept,
            active_handlers: 0,
            active_outbound: 0,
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
                self.refresh_selected_path(connection_id);
            } else if !self.log_state(SessionState::Connected) {
                // Defensive: a transition that did not publish still needs the
                // cleared recovery diagnostics observed by the UI.
                self.publish_diagnostics();
            }
        } else {
            self.hold_connection(slot);
        }
    }

    /// Retains a non-preferred connection as a direct-path candidate, or drains it.
    ///
    /// Retaining costs one extra live connection per contact for the hold window,
    /// so it happens only where a direct path is still possible: the mode must
    /// configure both relay and direct-IP transports, and the primary must not
    /// already be direct. Everywhere else the connection is drained immediately,
    /// exactly as before.
    fn hold_connection(&mut self, mut slot: ConnectionSlot) {
        let selected = self
            .primary
            .as_ref()
            .map(|primary| selected_path_from_connection(&primary.connection))
            .unwrap_or_else(SelectedPath::unknown);
        if !self.should_retain_standby(selected.kind) {
            self.start_draining(slot);
            return;
        }
        let hold = self.inner.config.standby_hold;
        slot.hold_until = Some(Instant::now() + hold);
        logging::log_event(
            "session",
            "peer_connection_standby",
            LogFields::default()
                .peer_str(self.peer.to_string())
                .connection(slot.connection.stable_id())
                .direction(slot.origin.as_str())
                .detail("hold_ms", hold.as_millis().to_string()),
        );
        #[cfg(test)]
        self.inner.record_standby_held();
        while self.standby.len() >= MAX_STANDBY_CONNECTIONS_PER_PEER {
            let displaced = self.standby.remove(0);
            self.release_standby_slot(displaced, "displaced");
        }
        self.standby.push(slot);
    }

    /// Returns whether this session retains a non-preferred connection.
    ///
    /// Production delegates entirely to [`should_hold_standby`]. Test builds can
    /// override it, because the test endpoint has no relay path to be held.
    fn should_retain_standby(&self, selected: SelectedPathKind) -> bool {
        #[cfg(test)]
        if self
            .inner
            .force_standby_retention
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return true;
        }
        should_hold_standby(self.inner.config.path_mode.transport_plan(), selected)
    }

    /// Releases every retained candidate for the given reason.
    fn release_standby(&mut self, reason: &'static str) {
        for slot in std::mem::take(&mut self.standby) {
            self.release_standby_slot(slot, reason);
        }
    }

    /// Releases the retained candidates whose hold window has elapsed.
    fn release_expired_standby(&mut self) {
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

    /// Returns the earliest hold deadline among the retained candidates.
    fn next_standby_deadline(&self) -> Option<Instant> {
        self.standby.iter().filter_map(|slot| slot.hold_until).min()
    }

    fn start_draining(&mut self, slot: ConnectionSlot) {
        let _ = slot.stop_accept.send(true);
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
        if slot.active_handlers == 0 && slot.active_outbound == 0 {
            slot.connection.close(0u32.into(), b"superseded connection");
        } else {
            self.draining.push(slot);
        }
    }

    async fn connection_closed(&mut self, connection_id: usize, reason: String) {
        let lost_connection = self
            .primary
            .as_ref()
            .filter(|slot| slot.connection.stable_id() == connection_id)
            .map(|slot| slot.connection.clone())
            .or_else(|| {
                self.standby
                    .iter()
                    .find(|slot| slot.connection.stable_id() == connection_id)
                    .map(|slot| slot.connection.clone())
            })
            .or_else(|| {
                self.draining
                    .iter()
                    .find(|slot| slot.connection.stable_id() == connection_id)
                    .map(|slot| slot.connection.clone())
            });
        let was_primary = self
            .primary
            .as_ref()
            .is_some_and(|slot| slot.connection.stable_id() == connection_id);
        let mut removed = false;
        if was_primary {
            self.primary = None;
            removed = true;
            self.log_state(SessionState::Disconnected);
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
            removed = true;
        } else if let Some(index) = self
            .draining
            .iter()
            .position(|slot| slot.connection.stable_id() == connection_id)
        {
            self.draining.swap_remove(index);
            removed = true;
        }
        if !removed {
            return;
        }
        if let Some(connection) = lost_connection.as_ref() {
            self.inner.log_connection_snapshot(
                "session",
                "peer_connection_lost_snapshot",
                self.peer,
                None,
                connection,
                None,
            );
        }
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
            .is_some_and(|active| active.connection_id == Some(connection_id))
            && let Some(active) = self.active.take()
        {
            active.command.cancellation.cancel();
            if let Some(task) = active.task {
                task.abort();
            }
            force_finish_command(
                &active.command,
                Err(DeliveryError::Transport("connection lost".into())),
            )
            .await;
        }
        // Losing the working connection is itself a recovery trigger. It counts
        // as one failure so the scheduled delay is the short reconnect delay,
        // and an escalation only happens if the following dial also fails.
        if self.primary.is_none() {
            self.dial.record_failure(reason);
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
        let mut keep = Vec::with_capacity(self.draining.len());
        for slot in self.draining.drain(..) {
            if slot.active_handlers == 0 && slot.active_outbound == 0 {
                slot.connection.close(0u32.into(), b"draining complete");
            } else {
                keep.push(slot);
            }
        }
        self.draining = keep;
    }

    async fn finish_shutdown(&mut self, reason: DeliveryError) {
        if self.state != SessionState::Closing {
            self.log_state(SessionState::Closing);
        }
        self.stopping = true;
        if let Some(active) = self.active.take() {
            if let Some(task) = active.task {
                task.abort();
            }
            force_finish_command(&active.command, Err(reason.clone())).await;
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
        // Recovery must not outlive the session: clearing the plan prevents a
        // scheduled attempt from being spawned after the actor is finished.
        self.dial.record_success();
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
            peer_id: PeerId::from_canonical(self.peer.to_string()),
            state,
            selected_path,
            connected_since,
            dial_failures: self.dial.failures,
            // The scheduled deadline is a Tokio instant for timer use; published
            // diagnostics use the standard instant type so application and TUI
            // data never depend on the Tokio runtime.
            next_dial_at: self.dial.next_at.map(Instant::into_std),
            last_dial_error: self.dial.last_error.clone(),
        }
    }

    /// Re-reads the selected-path snapshot for the primary connection and emits a
    /// Connected update when the event still belongs to the current primary.
    ///
    /// Updates from standby, draining, or replaced connections are ignored. The
    /// logical session timestamp is preserved. A primary that has become direct
    /// has no further use for a retained candidate, so the candidates are
    /// released here rather than left to their hold deadline.
    fn refresh_selected_path(&mut self, connection_id: usize) {
        let primary_id = self
            .primary
            .as_ref()
            .map(|slot| slot.connection.stable_id());
        if !should_apply_path_refresh(primary_id, connection_id, self.state) {
            return;
        }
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
            self.release_standby("direct_path_selected");
        }
    }
}

fn is_preferred(local: EndpointId, remote: EndpointId, origin: ConnectionOrigin) -> bool {
    match origin {
        ConnectionOrigin::Outbound => local < remote,
        ConnectionOrigin::Inbound => local > remote,
    }
}

/// Returns whether a non-preferred connection should be retained as a candidate.
///
/// Retention exists only to let the peer that lost the primary selection run
/// Iroh's NAT traversal. That requires direct-IP transports to be configured, a
/// relay to fall back on, and a primary that is not already direct. Any other
/// combination is a connection to drain immediately.
fn should_hold_standby(plan: TransportPlan, selected: SelectedPathKind) -> bool {
    plan.relay && plan.direct_ip && selected != SelectedPathKind::DirectIp
}

/// Returns whether a path-refresh event should update diagnostics for the session.
///
/// Path updates are accepted only from the current primary connection while the
/// external session state is `Connected`. Draining or replaced connection IDs are
/// ignored, including after the primary has already been cleared.
fn should_apply_path_refresh(
    primary_connection_id: Option<usize>,
    event_connection_id: usize,
    state: SessionState,
) -> bool {
    primary_connection_id == Some(event_connection_id) && state == SessionState::Connected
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
                            let _ = accept_control.send(SessionControl::AcceptLoopStopped);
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
            connection_id,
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
            if path_control
                .send(SessionControl::PathChanged { connection_id })
                .is_err()
            {
                break;
            }
        }
    });
}

/// Spawns one outbound exchange while retaining completion ownership in `SessionActor`.
///
/// The task performs network I/O only; it forwards the result to the actor through
/// [`SessionControl::OutboundFinished`] after resolving the command completion. This
/// preserves the actor's ownership of queue capacity, active-delivery tracking, and
/// connection lifecycle regardless of whether one stream succeeds or fails.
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
        finish_command(&command, result.clone()).await;
        let _ = control.send(SessionControl::OutboundFinished {
            message_id,
            connection_id,
            result,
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
    inner: Arc<TransportInner>,
    connection: Connection,
    connection_id: usize,
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
) {
    let mut stream = IrohDeliveryStream::new(send, recv);
    let stream_id = stream.stream_id();
    let cancellation = DeliveryCancellation::new();
    let authorisation_inner = inner.clone();
    let mut message_id = None;
    let result = inbound_exchange(
        &mut stream,
        PeerId::from_canonical(peer.to_string()),
        &inner.incoming_tx,
        Instant::now() + INBOUND_STREAM_TIMEOUT,
        &cancellation,
        move || async move { authorisation_inner.contacts.contains(&peer).await },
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

async fn force_finish_command(
    command: &QueuedDelivery,
    result: Result<DeliveryReceipt, DeliveryError>,
) {
    command.cancellation.cancel();
    resolve_once(&command.completion, result).await;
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

    #[test]
    fn path_refresh_accepts_only_primary_connected_connection() {
        assert!(should_apply_path_refresh(
            Some(7),
            7,
            SessionState::Connected
        ));
        assert!(!should_apply_path_refresh(
            Some(7),
            8,
            SessionState::Connected
        ));
        assert!(!should_apply_path_refresh(None, 7, SessionState::Connected));
        assert!(!should_apply_path_refresh(
            Some(7),
            7,
            SessionState::Connecting
        ));
        assert!(!should_apply_path_refresh(
            Some(7),
            7,
            SessionState::Disconnected
        ));
    }

    /// Retention is a direct-path tactic, so it must be off wherever a direct
    /// path is impossible or already in use.
    #[test]
    fn standby_is_retained_only_while_a_direct_path_is_still_possible() {
        let auto = IrohPathMode::Auto.transport_plan();
        let relay_only = IrohPathMode::RelayOnly.transport_plan();
        let direct_only = IrohPathMode::DirectOnly.transport_plan();

        assert!(should_hold_standby(auto, SelectedPathKind::Relay));
        assert!(should_hold_standby(auto, SelectedPathKind::Unknown));
        assert!(should_hold_standby(auto, SelectedPathKind::Custom));
        assert!(!should_hold_standby(auto, SelectedPathKind::DirectIp));

        // Without IP transports Iroh cannot hole-punch at all, and without
        // relays there is no slower path to improve on.
        assert!(!should_hold_standby(relay_only, SelectedPathKind::Relay));
        assert!(!should_hold_standby(direct_only, SelectedPathKind::Relay));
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

    /// The dial plan must never hold an in-flight attempt and a schedule at once.
    #[test]
    fn dial_plan_keeps_attempt_and_schedule_mutually_exclusive() {
        let mut plan = DialPlan::new();
        assert!(!plan.in_flight);
        assert!(plan.next_at.is_none());

        plan.start_attempt();
        assert!(plan.in_flight);
        assert!(plan.next_at.is_none());

        plan.record_failure("boom".to_owned());
        assert!(!plan.in_flight);
        assert_eq!(plan.failures, 1);
        assert_eq!(plan.last_error.as_deref(), Some("boom"));

        let scheduled = Instant::now() + Duration::from_millis(50);
        plan.schedule_at(scheduled);
        assert!(!plan.in_flight);
        assert_eq!(plan.next_at, Some(scheduled));

        plan.record_success();
        assert_eq!(plan.failures, 0);
        assert!(plan.next_at.is_none());
        assert!(plan.last_error.is_none());
    }
}
