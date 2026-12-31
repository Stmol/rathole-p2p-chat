//! Bridge between TUI effects, persisted contacts, relay configuration, and the
//! live chat transport.
//!
//! [`ChatSession`] owns one background [`SessionRuntime`] task. The runtime
//! serializes contact and relay persistence, transport rebuilds, and UI effects
//! while forwarding incoming messages and connection observations back to the
//! TUI as commands.

use std::time::Instant;

use anyhow::Result;
use iroh::SecretKey;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

use crate::{
    domain::{
        connection::{ContactConnectionState, ContactRecovery},
        contact::Contact,
        identity::PeerId,
        relay::{RelayServer, RelaySource},
    },
    logging::{self, LogFields},
    network::chat::{
        ChatClient, ChatStartError, ChatTransport, ChatTransportConfig, DeliveryError,
        DeliveryReceipt, IncomingText, IrohPathMode, PeerConnectionEvent, relay_urls_from_servers,
    },
    storage::{ContactRepository, RelayRepository},
    tui::{ContactView, DeliveryState, RelayView, UiCommand, UiEffect},
};

/// Background owner of the application's chat transport and UI bridge.
///
/// Dropping this value does not synchronously tear down the transport; callers
/// use [`ChatSession::shutdown`] so the runtime can close its endpoint and join
/// its task explicitly.
pub(crate) struct ChatSession {
    /// One-shot signal used to request runtime shutdown.
    shutdown_tx: oneshot::Sender<()>,
    /// Join handle of the task that owns the session runtime.
    join: JoinHandle<Result<()>>,
}

/// Everything the chat session needs before it can start.
///
/// Bundled to keep the start entry point readable: the session needs both
/// repositories, the device secret (retained so a later transport rebind can
/// reuse the same peer identity), the initial contact list, the local relay
/// configuration, and the transport configuration.
pub(crate) struct ChatSessionStartup<R> {
    /// Device secret for the chat endpoint.
    ///
    /// Retained for the session lifetime so rebuilding the endpoint for a new
    /// transport mode keeps the same [`PeerId`] and leaves stored contacts valid.
    pub(crate) secret_key: SecretKey,
    /// Locally stored contacts.
    pub(crate) contacts: Vec<Contact>,
    /// Local relay configuration, including disabled entries.
    pub(crate) relays: Vec<RelayServer>,
    /// Contact persistence.
    pub(crate) repository: R,
    /// Relay configuration persistence.
    pub(crate) relay_repository: Box<dyn RelayRepository + Send + Sync>,
    /// Transport configuration applied on start.
    pub(crate) transport: ChatTransportConfig,
}

impl ChatSession {
    /// Starts the chat session and its background runtime.
    ///
    /// Returns once the transport is bound. Network work, contact updates, and
    /// transport rebuilds then run on the spawned runtime task until
    /// [`Self::shutdown`] is called.
    pub(crate) async fn start<R>(
        startup: ChatSessionStartup<R>,
        effect_rx: mpsc::Receiver<UiEffect>,
        command_tx: std::sync::mpsc::Sender<UiCommand>,
    ) -> Result<Self>
    where
        R: ContactRepository + Send + Sync + 'static,
    {
        let ChatSessionStartup {
            secret_key,
            contacts,
            relays,
            repository,
            relay_repository,
            transport: config,
        } = startup;
        logging::log_event(
            "session",
            "chat_session_start_requested",
            LogFields::default()
                .contacts(contacts.len())
                .detail("path_mode", config.path_mode.as_str())
                .detail("relay_count", relays.len().to_string()),
        );
        let peer_ids = contacts
            .iter()
            .map(|contact| contact.peer_id().clone())
            .collect::<Vec<_>>();
        let relay_urls = relay_urls_from_servers(&relays).map_err(|error| {
            logging::log_warn(
                "session",
                "chat_relay_configuration_rejected",
                LogFields::default().error(&error),
            );
            anyhow::Error::msg(error.to_string())
        })?;
        let (transport, client, incoming_rx, connection_events_rx) =
            match ChatTransport::start_with_config(secret_key.clone(), peer_ids, config, relay_urls)
                .await
            {
                Ok(result) => result,
                Err(error) => {
                    logging::log_warn(
                        "session",
                        "chat_transport_start_failed",
                        LogFields::default().error(&error),
                    );
                    return Err(anyhow::Error::msg(error));
                }
            };
        logging::log_event("session", "chat_transport_started", LogFields::default());
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let runtime = SessionRuntime {
            secret_key,
            transport,
            client,
            incoming_rx,
            connection_events_rx,
            effect_rx,
            command_tx,
            contacts,
            relays,
            repository,
            relay_repository,
            transport_config: config,
            shutdown_rx,
        };
        let join = tokio::spawn(runtime.run());
        logging::log_event("session", "chat_session_started", LogFields::default());
        Ok(Self { shutdown_tx, join })
    }

    pub(crate) async fn shutdown(self) -> Result<()> {
        logging::log_event(
            "session",
            "chat_session_shutdown_requested",
            LogFields::default(),
        );
        let _ = self.shutdown_tx.send(());
        let result = match self.join.await {
            Ok(result) => result,
            Err(error) if error.is_cancelled() => Ok(()),
            Err(error) => Err(anyhow::Error::msg(error.to_string())),
        };
        logging::log_event(
            "session",
            "chat_session_shutdown_completed",
            LogFields::default().status(if result.is_ok() { "ok" } else { "error" }),
        );
        result
    }
}

/// A new endpoint or allowlist is committed before the previous resources
/// are joined. A cleanup warning must never reverse that change in the UI.
enum AppliedTransport {
    Clean,
    PreviousShutdownFailed(ChatStartError),
}

/// Mutable event-loop state owned by the background chat-session task.
///
/// The runtime receives UI effects and transport events from asynchronous
/// channels and emits synchronous UI commands. It is the only owner of the
/// in-memory contact and relay snapshots used for persistence decisions, and it
/// is the single place where a transport rebuild is applied or refused.
struct SessionRuntime<R> {
    /// Device secret, retained so a transport rebuild keeps the same peer id.
    secret_key: SecretKey,
    /// Live endpoint owner, replaced only by a successful rebuild.
    transport: ChatTransport,
    /// Client view used for state-sensitive sends and contact checks.
    client: ChatClient,
    /// Incoming messages accepted by the transport.
    incoming_rx: mpsc::Receiver<IncomingText>,
    /// Runtime connection and recovery observations from peer sessions.
    connection_events_rx: mpsc::UnboundedReceiver<PeerConnectionEvent>,
    /// Effects emitted by the TUI.
    effect_rx: mpsc::Receiver<UiEffect>,
    /// Synchronous command channel consumed by the TUI loop.
    command_tx: std::sync::mpsc::Sender<UiCommand>,
    /// Current persisted contact snapshot used for stale-event guards.
    contacts: Vec<Contact>,
    /// Local relay configuration, including disabled entries.
    relays: Vec<RelayServer>,
    /// Contact persistence.
    repository: R,
    /// Relay configuration persistence.
    relay_repository: Box<dyn RelayRepository + Send + Sync>,
    /// Transport configuration currently applied to the live endpoint.
    transport_config: ChatTransportConfig,
    /// One-shot shutdown receiver for the runtime loop.
    shutdown_rx: oneshot::Receiver<()>,
}

impl<R: ContactRepository> SessionRuntime<R> {
    /// Selects over shutdown, transport input, connection events, and UI effects.
    ///
    /// When the loop ends, transport shutdown is awaited before the result is
    /// returned, so the application never leaves the endpoint owner detached.
    async fn run(mut self) -> Result<()> {
        logging::log_event("session", "session_runtime_started", LogFields::default());
        loop {
            tokio::select! {
                _ = &mut self.shutdown_rx => break,
                Some(incoming) = self.incoming_rx.recv() => self.publish_incoming(incoming),
                Some(event) = self.connection_events_rx.recv() => {
                    self.handle_connection_event(event);
                }
                Some(effect) = self.effect_rx.recv() => {
                    self.handle_effect(effect).await;
                }
                else => break,
            }
        }
        logging::log_event("session", "session_runtime_stopping", LogFields::default());
        let result = self.transport.shutdown().await.map_err(anyhow::Error::msg);
        logging::log_event(
            "session",
            "session_runtime_stopped",
            LogFields::default().status(if result.is_ok() { "ok" } else { "error" }),
        );
        result
    }

    fn publish_incoming(&self, incoming: IncomingText) {
        logging::log_event(
            "session",
            "incoming_message_received",
            LogFields::default()
                .peer(&incoming.peer_id)
                .message(&incoming.message_id)
                .body_bytes(incoming.body.len())
                .sent_at(incoming.sent_at_unix_ms),
        );
        self.emit(UiCommand::IncomingMessage {
            peer_id: incoming.peer_id,
            message_id: incoming.message_id,
            sent_at_unix_ms: incoming.sent_at_unix_ms,
            body: incoming.body,
        });
    }

    /// Forwards connection changes only for contacts still present locally.
    ///
    /// This guard stops a late event from resurrecting a removed contact in the
    /// TUI after the allowlist and repository were already updated.
    fn handle_connection_event(&self, event: PeerConnectionEvent) {
        if !self
            .contacts
            .iter()
            .any(|contact| contact.peer_id() == &event.peer_id)
        {
            logging::log_event(
                "session",
                "peer_connection_event_ignored",
                LogFields::default()
                    .peer(&event.peer_id)
                    .status(event.state.as_str())
                    .reason("unknown_or_removed_contact"),
            );
            return;
        }
        self.emit(UiCommand::PeerConnectionStateChanged {
            peer_id: event.peer_id,
            state: event.state,
            selected_path: event.selected_path,
            connected_since: event.connected_since,
            recovery: ContactRecovery {
                dial_failures: event.dial_failures,
                next_dial_at: event.next_dial_at,
                last_dial_error: event.last_dial_error,
            },
        });
    }

    async fn handle_effect(&mut self, effect: UiEffect) {
        log_ui_effect(&effect);
        match effect {
            UiEffect::PersistContact(peer_id) => {
                self.persist_contact(peer_id).await;
            }
            UiEffect::RemoveContact(peer_id) => {
                self.remove_contact(peer_id).await;
            }
            UiEffect::RetryContact(peer_id) => {
                self.retry_contact(peer_id).await;
            }
            UiEffect::SetTransportMode(mode) => {
                self.set_transport_mode(mode).await;
            }
            UiEffect::SetRelayEnabled { url, enabled } => {
                let mut candidate = self.relays.clone();
                if let Some(relay) = candidate.iter_mut().find(|relay| relay.url == url) {
                    relay.enabled = enabled;
                }
                self.apply_relay_change(candidate).await;
            }
            UiEffect::AddRelay { url } => {
                let mut candidate = self.relays.clone();
                match normalise_relay_url(&url) {
                    Ok(url) if candidate.iter().any(|relay| relay.url == url) => {
                        self.emit(UiCommand::ShowStatus(
                            "Relay is already configured".to_owned(),
                        ));
                    }
                    Ok(url) => {
                        candidate.push(RelayServer::new(url, RelaySource::User));
                        self.apply_relay_change(candidate).await;
                    }
                    Err(error) => {
                        self.emit(UiCommand::ShowStatus(format!("Invalid relay URL: {error}")));
                    }
                }
            }
            UiEffect::RemoveRelay { url } => {
                let mut candidate = self.relays.clone();
                // Only user relays may be removed, mirroring the menu rule: the
                // shipped set is restored from the binary, not deleted.
                candidate.retain(|relay| !(relay.url == url && relay.source == RelaySource::User));
                self.apply_relay_change(candidate).await;
            }
            UiEffect::CopyText(text) => {
                let command = match arboard::Clipboard::new()
                    .and_then(|mut clipboard| clipboard.set_text(text))
                {
                    Ok(()) => UiCommand::ShowStatus("Peer ID copied".to_owned()),
                    Err(error) => UiCommand::ShowStatus(format!("Could not copy peer ID: {error}")),
                };
                self.emit(command);
            }
            UiEffect::SendText { peer_id, body } => {
                self.send_text(peer_id, body).await;
            }
        }
    }

    fn emit(&self, command: UiCommand) {
        emit_command(&self.command_tx, command);
    }

    async fn send_text(&self, peer_id: PeerId, body: String) {
        let queued_body = body.clone();
        let request_started = Instant::now();
        logging::log_event(
            "session",
            "message_send_requested",
            LogFields::default().peer(&peer_id).body_bytes(body.len()),
        );
        match self.client.send_text(peer_id.clone(), body).await {
            Ok(handle) => {
                let message_id = handle.message_id;
                let sent_at_unix_ms = handle.sent_at_unix_ms;
                logging::log_event(
                    "session",
                    "message_queue_admitted",
                    LogFields::default()
                        .peer(&peer_id)
                        .message(&message_id)
                        .body_bytes(queued_body.len())
                        .sent_at(sent_at_unix_ms)
                        .duration(elapsed_ms(request_started)),
                );
                self.emit(UiCommand::OutgoingQueued {
                    peer_id: peer_id.clone(),
                    message_id,
                    sent_at_unix_ms,
                    body: queued_body,
                });
                let command_tx = self.command_tx.clone();
                let delivery_started = request_started;
                tokio::spawn(async move {
                    let delivery = map_delivery(handle.wait().await);
                    logging::log_event(
                        "session",
                        "message_delivery_settled",
                        LogFields::default()
                            .peer(&peer_id)
                            .message(&message_id)
                            .status(delivery.as_str())
                            .duration(elapsed_ms(delivery_started)),
                    );
                    emit_command(
                        &command_tx,
                        UiCommand::OutgoingSettled {
                            peer_id,
                            message_id,
                            delivery,
                        },
                    );
                });
            }
            Err(error) => {
                logging::log_warn(
                    "session",
                    "message_send_rejected",
                    LogFields::default()
                        .peer(&peer_id)
                        .error(&error)
                        .duration(elapsed_ms(request_started)),
                );
                self.emit(UiCommand::SendRejected {
                    peer_id,
                    message: send_error_message(&error).to_owned(),
                });
            }
        }
    }

    async fn persist_contact(&mut self, peer_id: PeerId) {
        logging::log_event(
            "session",
            "contact_add_requested",
            LogFields::default().peer(&peer_id),
        );
        let Some(candidate) = add_contact_candidate(&self.contacts, &peer_id) else {
            self.emit(UiCommand::ContactAlreadyExists(peer_id));
            return;
        };
        match replace_contacts(
            &self.transport,
            &self.repository,
            &mut self.contacts,
            candidate,
        )
        .await
        {
            Ok(applied) => {
                logging::log_event(
                    "session",
                    "contact_added",
                    LogFields::default().peer(&peer_id),
                );
                let mut contact = ContactView::from_peer_id(peer_id);
                contact.connection_state = ContactConnectionState::Connecting;
                self.emit(UiCommand::ContactAdded(contact));
                self.report_contact_cleanup(applied);
            }
            Err(PersistError::Repository(error)) => {
                logging::log_warn(
                    "session",
                    "contact_add_persist_failed",
                    LogFields::default().peer(&peer_id).error(&error),
                );
                self.emit(UiCommand::ShowStatus(format!(
                    "Could not save contact: {error}"
                )));
            }
            Err(PersistError::Transport(error)) => {
                logging::log_warn(
                    "session",
                    "contact_add_transport_update_failed",
                    LogFields::default().peer(&peer_id).error(&error),
                );
                self.emit(UiCommand::ShowStatus(format!(
                    "Contact saved. Live chat update failed: {error}"
                )));
            }
        }
    }

    /// Applies a new transport mode, rebuilding the endpoint when it changes.
    ///
    /// The mode is stored before the rebuild so the new endpoint is bound with
    /// it, and restored when the rebuild fails, because a failed bind leaves the
    /// previous endpoint running and therefore still using the previous mode.
    ///
    /// A mode that needs relays is refused up front when the configuration enables
    /// none, so the user learns what to fix instead of reading a bind failure.
    async fn set_transport_mode(&mut self, mode: IrohPathMode) {
        if self.transport_config.path_mode == mode {
            self.emit(UiCommand::ShowStatus(format!(
                "Transport is already {}",
                mode.display_label()
            )));
            return;
        }
        if let Some(message) = self.missing_relay_message(mode) {
            self.emit(UiCommand::ShowStatus(message));
            return;
        }
        let previous = self.transport_config.path_mode;
        self.transport_config.path_mode = mode;
        match self.rebuild_transport().await {
            Ok(applied) => {
                logging::log_event(
                    "session",
                    "transport_mode_applied",
                    LogFields::default().detail("path_mode", mode.as_str()),
                );
                self.emit(UiCommand::TransportModeChanged(mode));
                self.report_applied_transport(applied);
            }
            Err(error) => {
                self.transport_config.path_mode = previous;
                logging::log_warn(
                    "session",
                    "transport_mode_apply_failed",
                    LogFields::default()
                        .detail("path_mode", mode.as_str())
                        .error(&error),
                );
                self.emit(UiCommand::ShowStatus(format!(
                    "Could not change transport: {error}"
                )));
            }
        }
    }

    /// Returns why `mode` cannot be applied for lack of enabled relays.
    ///
    /// `None` means the mode is applicable: either it does not use relays at all,
    /// or at least one configured relay is enabled. Shared by the explicit mode
    /// switch so the user gets one consistent explanation instead of a bind error.
    fn missing_relay_message(&self, mode: IrohPathMode) -> Option<String> {
        if !mode.uses_relay() || self.relays.iter().any(|relay| relay.enabled) {
            return None;
        }
        Some(format!(
            "Cannot use {} with every relay disabled; enable a relay first",
            mode.display_label()
        ))
    }

    /// Persists a relay configuration change and rebuilds the endpoint.
    ///
    /// The in-memory list is only replaced once the write succeeds, so a failed
    /// save leaves configuration and runtime unchanged. When the rebuild fails the
    /// list is rolled back as well: the failed bind never replaced the live
    /// endpoint, so the previous configuration is still the one in effect.
    ///
    /// This is the single chokepoint for relay changes. A change that would leave
    /// a relay-using mode without any enabled relay is refused here, before it is
    /// persisted, so configuration, the live endpoint, and the display can never
    /// disagree about whether a relay is available.
    async fn apply_relay_change(&mut self, candidate: Vec<RelayServer>) {
        if candidate == self.relays {
            return;
        }
        let enabled_count = candidate.iter().filter(|relay| relay.enabled).count();
        if enabled_count == 0 && self.transport_config.path_mode.uses_relay() {
            logging::log_warn(
                "session",
                "relay_configuration_refused",
                LogFields::default()
                    .reason("last_enabled_relay")
                    .detail("path_mode", self.transport_config.path_mode.as_str()),
            );
            self.emit(UiCommand::ShowStatus(format!(
                "Cannot disable the last relay while the transport is {}",
                self.transport_config.path_mode.display_label()
            )));
            return;
        }
        if let Err(error) = self.relay_repository.replace(&candidate) {
            logging::log_warn(
                "session",
                "relay_configuration_persist_failed",
                LogFields::default().error(&error),
            );
            self.emit(UiCommand::ShowStatus(format!(
                "Could not save relay configuration: {error}"
            )));
            return;
        }
        let previous = std::mem::replace(&mut self.relays, candidate);
        match self.rebuild_transport().await {
            Ok(applied) => {
                logging::log_event(
                    "session",
                    "relay_configuration_applied",
                    LogFields::default()
                        .detail("relay_count", self.relays.len().to_string())
                        .detail(
                            "enabled_count",
                            self.relays.iter().filter(|r| r.enabled).count().to_string(),
                        ),
                );
                self.publish_relays();
                if matches!(applied, AppliedTransport::PreviousShutdownFailed(_)) {
                    self.report_applied_transport(applied);
                }
            }
            Err(error) => {
                self.relays = previous;
                let mut message = format!("Could not apply relay configuration: {error}");
                if let Err(restore) = self.relay_repository.replace(&self.relays) {
                    message = format!("Could not restore saved relays: {restore}. {message}");
                    logging::log_warn(
                        "session",
                        "relay_configuration_rollback_persist_failed",
                        LogFields::default().error(&restore),
                    );
                }
                logging::log_warn(
                    "session",
                    "relay_configuration_apply_failed",
                    LogFields::default().error(&error),
                );
                self.publish_relays();
                self.emit(UiCommand::ShowStatus(message));
            }
        }
    }

    /// Binds a new endpoint for the current transport configuration.
    ///
    /// Iroh fixes both the transport set and relay selection at bind time, so
    /// changing either requires a new endpoint. The device secret is reused, which
    /// keeps the peer id and every stored contact valid; only live connections are
    /// dropped, and each contact session re-establishes itself through its normal
    /// recovery schedule.
    ///
    /// The new endpoint is bound before the previous one is closed, so a bind
    /// failure leaves the running transport untouched. The overlap is bounded to
    /// the swap itself because the previous endpoint is closed immediately after,
    /// and the previous endpoint is unusable for new work the moment it is
    /// replaced.
    async fn rebuild_transport(&mut self) -> Result<AppliedTransport, ChatStartError> {
        let peer_ids = self
            .contacts
            .iter()
            .map(|contact| contact.peer_id().clone())
            .collect::<Vec<_>>();
        let relay_urls = relay_urls_from_servers(&self.relays)?;
        logging::log_event(
            "session",
            "transport_rebuild_requested",
            LogFields::default()
                .detail("path_mode", self.transport_config.path_mode.as_str())
                .detail("relay_count", relay_urls.len().to_string()),
        );
        let (transport, client, incoming_rx, connection_events_rx) =
            ChatTransport::start_with_config(
                self.secret_key.clone(),
                peer_ids,
                self.transport_config,
                relay_urls,
            )
            .await?;
        let previous = std::mem::replace(&mut self.transport, transport);
        self.client = client;
        // The sender may already hold a receipt for each buffered message.
        // Stop admission before draining so a busy peer cannot delay the swap.
        self.incoming_rx.close();
        while let Some(incoming) = self.incoming_rx.recv().await {
            self.publish_incoming(incoming);
        }
        self.incoming_rx = incoming_rx;
        self.connection_events_rx = connection_events_rx;
        let applied = if let Err(error) = previous.shutdown().await {
            logging::log_warn(
                "session",
                "transport_rebuild_previous_shutdown_failed",
                LogFields::default().error(&error),
            );
            AppliedTransport::PreviousShutdownFailed(error)
        } else {
            AppliedTransport::Clean
        };
        logging::log_event(
            "session",
            "transport_rebuild_completed",
            LogFields::default(),
        );
        Ok(applied)
    }

    fn report_applied_transport(&self, applied: AppliedTransport) {
        let mode = self.transport_config.path_mode.display_label();
        let message = match applied {
            AppliedTransport::Clean => format!("Transport: {mode}"),
            AppliedTransport::PreviousShutdownFailed(error) => {
                format!("{mode} active. Previous transport: {error}")
            }
        };
        self.emit(UiCommand::ShowStatus(message));
    }

    /// Publishes the current relay configuration to the TUI.
    fn publish_relays(&self) {
        self.emit(UiCommand::RelaysReplaced(
            self.relays
                .iter()
                .enumerate()
                .map(|(id, relay)| RelayView {
                    id,
                    url: relay.url.clone(),
                    source: relay.source,
                    enabled: relay.enabled,
                })
                .collect(),
        ));
    }

    /// Requests recovery even if a primary still exists. Connection events
    /// report the outcome separately from acceptance of the request.
    async fn retry_contact(&self, peer_id: PeerId) {
        logging::log_event(
            "session",
            "contact_reconnect_requested",
            LogFields::default().peer(&peer_id),
        );
        match self.client.request_dial(&peer_id).await {
            Ok(()) => self.emit(UiCommand::ShowStatus("Reconnect requested".to_owned())),
            Err(error) => {
                logging::log_warn(
                    "session",
                    "contact_reconnect_rejected",
                    LogFields::default().peer(&peer_id).error(&error),
                );
                let message = match error {
                    DeliveryError::NotAContact => "Contact is not available",
                    DeliveryError::PeerNotConnected => "Contact session is not ready",
                    _ => "Could not start a reconnect",
                };
                self.emit(UiCommand::ShowStatus(message.to_owned()));
            }
        }
    }

    async fn remove_contact(&mut self, peer_id: PeerId) {
        logging::log_event(
            "session",
            "contact_remove_requested",
            LogFields::default().peer(&peer_id),
        );
        let Some((removed, candidate)) = remove_contact_candidate(&self.contacts, &peer_id) else {
            self.emit(UiCommand::ShowStatus(
                "Contact was already removed".to_owned(),
            ));
            return;
        };
        if let Some(state) = self.client.connection_state(&peer_id).await
            && !crate::domain::contact::removal_allowed(removed.account_id(), state)
        {
            self.emit(UiCommand::ShowStatus(
                "Contact cannot be removed while connection check is in progress".to_owned(),
            ));
            return;
        }
        match replace_contacts(
            &self.transport,
            &self.repository,
            &mut self.contacts,
            candidate,
        )
        .await
        {
            Ok(applied) => {
                logging::log_event(
                    "session",
                    "contact_removed",
                    LogFields::default().peer(&peer_id),
                );
                self.emit(UiCommand::ContactRemoved(peer_id));
                self.report_contact_cleanup(applied);
            }
            Err(PersistError::Repository(error)) => {
                logging::log_warn(
                    "session",
                    "contact_remove_persist_failed",
                    LogFields::default().peer(&peer_id).error(&error),
                );
                self.emit(UiCommand::ShowStatus(format!(
                    "Could not remove contact: {error}"
                )));
            }
            Err(PersistError::Transport(error)) => {
                logging::log_warn(
                    "session",
                    "contact_remove_transport_update_failed",
                    LogFields::default().peer(&peer_id).error(&error),
                );
                self.emit(UiCommand::ShowStatus(format!(
                    "Contact removed from storage. Live chat update failed: {error}"
                )));
            }
        }
    }

    fn report_contact_cleanup(&self, applied: ContactUpdate) {
        let mut warnings = Vec::new();
        if let Some(error) = applied.sync_warning {
            logging::log_warn(
                "session",
                "contact_sync_failed",
                LogFields::default().error(&error),
            );
            warnings.push(format!("Change may not survive a crash. {error}"));
        }
        if let AppliedTransport::PreviousShutdownFailed(error) = applied.transport {
            logging::log_warn(
                "session",
                "contact_cleanup_failed",
                LogFields::default().error(&error),
            );
            warnings.push(error.to_string());
        }
        if !warnings.is_empty() {
            self.emit(UiCommand::ShowStatus(format!(
                "Contacts updated. {}",
                warnings.join(" ")
            )));
        }
    }
}

fn emit_command(command_tx: &std::sync::mpsc::Sender<UiCommand>, command: UiCommand) {
    log_ui_command(&command);
    if command_tx.send(command).is_err() {
        logging::log_warn("session", "ui_command_dropped", LogFields::default());
    }
}

/// Validates and canonicalises a relay URL entered by the local user.
///
/// Parsing through Iroh's relay URL type guarantees the stored value is one the
/// transport can actually use, and returning its display form keeps a single
/// canonical spelling in configuration so duplicate detection by URL works.
fn normalise_relay_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("relay URL must not be empty".to_owned());
    }
    crate::network::chat::parse_public_relay_url(trimmed).map(|url| url.to_string())
}

fn map_delivery(result: Result<DeliveryReceipt, DeliveryError>) -> DeliveryState {
    match result {
        Ok(_) => DeliveryState::Delivered,
        Err(DeliveryError::Rejected(_)) => DeliveryState::Rejected,
        // After admission these errors can all interrupt an exchange after
        // publication at the peer. Neither timeout nor teardown carries a
        // write stage, and an invalid receipt proves nothing about acceptance.
        Err(
            DeliveryError::TimedOut
            | DeliveryError::Transport(_)
            | DeliveryError::PathStalled
            | DeliveryError::ProtocolViolation
            | DeliveryError::ShutDown
            | DeliveryError::NotAContact,
        ) => DeliveryState::Unconfirmed,
        Err(
            DeliveryError::PeerNotConnected
            | DeliveryError::PeerConnectionPending
            | DeliveryError::Validation(_)
            | DeliveryError::QueueFull,
        ) => DeliveryState::Failed,
    }
}

fn send_error_message(error: &DeliveryError) -> &'static str {
    match error {
        DeliveryError::Validation(_) => "Message is too long",
        DeliveryError::QueueFull => "Message queue is full",
        DeliveryError::NotAContact => "Contact is not available",
        DeliveryError::PeerConnectionPending => "Peer connection is being checked",
        DeliveryError::PeerNotConnected => "Peer is not connected",
        DeliveryError::TimedOut => "Message timed out",
        DeliveryError::PathStalled => "Peer connection stopped carrying data",
        DeliveryError::Rejected(_) => "Message was rejected",
        DeliveryError::Transport(_) | DeliveryError::ProtocolViolation => "Transport failed",
        DeliveryError::ShutDown => "Chat is shutting down",
    }
}

fn log_ui_effect(effect: &UiEffect) {
    let (event, fields) = match effect {
        UiEffect::PersistContact(peer_id) => (
            "ui_effect_persist_contact",
            LogFields::default().peer(peer_id),
        ),
        UiEffect::RemoveContact(peer_id) => (
            "ui_effect_remove_contact",
            LogFields::default().peer(peer_id),
        ),
        UiEffect::RetryContact(peer_id) => (
            "ui_effect_retry_contact",
            LogFields::default().peer(peer_id),
        ),
        UiEffect::SetTransportMode(mode) => (
            "ui_effect_set_transport_mode",
            LogFields::default().detail("path_mode", mode.as_str()),
        ),
        UiEffect::SetRelayEnabled { enabled, .. } => (
            "ui_effect_set_relay_enabled",
            LogFields::default().detail("enabled", enabled.to_string()),
        ),
        UiEffect::AddRelay { .. } => ("ui_effect_add_relay", LogFields::default()),
        UiEffect::RemoveRelay { .. } => ("ui_effect_remove_relay", LogFields::default()),
        UiEffect::CopyText(text) => (
            "ui_effect_copy_text",
            LogFields::default().detail("text_bytes", text.len().to_string()),
        ),
        UiEffect::SendText { peer_id, body } => (
            "ui_effect_send_text",
            LogFields::default().peer(peer_id).body_bytes(body.len()),
        ),
    };
    logging::log_event("session", event, fields);
}

fn log_ui_command(command: &UiCommand) {
    let (event, fields) = match command {
        UiCommand::ContactAdded(contact) => (
            "ui_command_contact_added",
            LogFields::default().peer(&contact.peer_id),
        ),
        UiCommand::ContactAlreadyExists(peer_id) => (
            "ui_command_contact_already_exists",
            LogFields::default().peer(peer_id),
        ),
        UiCommand::ContactRemoved(peer_id) => (
            "ui_command_contact_removed",
            LogFields::default().peer(peer_id),
        ),
        UiCommand::OutgoingQueued {
            peer_id,
            message_id,
            sent_at_unix_ms,
            body,
        } => (
            "ui_command_outgoing_queued",
            LogFields::default()
                .peer(peer_id)
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
        ),
        UiCommand::OutgoingSettled {
            peer_id,
            message_id,
            delivery,
        } => (
            "ui_command_outgoing_settled",
            LogFields::default()
                .peer(peer_id)
                .message(message_id)
                .status(delivery.as_str()),
        ),
        UiCommand::SendRejected { peer_id, message } => (
            "ui_command_send_rejected",
            LogFields::default()
                .peer(peer_id)
                .detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::IncomingMessage {
            peer_id,
            message_id,
            sent_at_unix_ms,
            body,
        } => (
            "ui_command_incoming_message",
            LogFields::default()
                .peer(peer_id)
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
        ),
        UiCommand::ShowStatus(message) => (
            "ui_command_show_status",
            LogFields::default().detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::RelaysReplaced(relays) => (
            "ui_command_relays_replaced",
            LogFields::default().detail("relay_count", relays.len().to_string()),
        ),
        UiCommand::TransportModeChanged(mode) => (
            "ui_command_transport_mode_changed",
            LogFields::default().detail("path_mode", mode.as_str()),
        ),
        UiCommand::ClearChat(contact_id) => (
            "ui_command_clear_chat",
            LogFields::default().peer(contact_id),
        ),
        UiCommand::PeerConnectionStateChanged {
            peer_id,
            state,
            selected_path,
            ..
        } => (
            "ui_command_peer_connection_state_changed",
            LogFields::default()
                .peer(peer_id)
                .status(state.as_str())
                .detail("path_kind", selected_path.kind.as_str()),
        ),
    };
    logging::log_event("session", event, fields);
}

fn elapsed_ms(started_at: Instant) -> u64 {
    started_at
        .elapsed()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn add_contact_candidate(contacts: &[Contact], peer_id: &PeerId) -> Option<Vec<Contact>> {
    if contacts.iter().any(|contact| contact.peer_id() == peer_id) {
        return None;
    }
    let mut candidate = contacts.to_vec();
    candidate.push(Contact::new(peer_id.clone()));
    Some(candidate)
}

fn remove_contact_candidate(
    contacts: &[Contact],
    peer_id: &PeerId,
) -> Option<(Contact, Vec<Contact>)> {
    let index = contacts
        .iter()
        .position(|contact| contact.peer_id() == peer_id)?;
    let mut candidate = contacts.to_vec();
    let removed = candidate.remove(index);
    Some((removed, candidate))
}

enum PersistError {
    Repository(anyhow::Error),
    Transport(ChatStartError),
}

struct ContactUpdate {
    transport: AppliedTransport,
    sync_warning: Option<crate::storage::ParentSyncError>,
}

async fn replace_contacts<R: ContactRepository>(
    transport: &ChatTransport,
    repository: &R,
    contacts: &mut Vec<Contact>,
    candidate: Vec<Contact>,
) -> Result<ContactUpdate, PersistError> {
    // A parent sync failure happens after atomic replacement. Keep live
    // permissions consistent with the document that the next launch sees.
    let sync_warning = match repository.replace(&candidate) {
        Ok(()) => None,
        Err(error) => Some(
            error
                .downcast::<crate::storage::ParentSyncError>()
                .map_err(PersistError::Repository)?,
        ),
    };
    let applied = match transport
        .replace_contacts(candidate.iter().map(|contact| contact.peer_id().clone()))
        .await
    {
        Ok(()) => AppliedTransport::Clean,
        Err(error @ ChatStartError::Shutdown(_)) => AppliedTransport::PreviousShutdownFailed(error),
        Err(error) => return Err(PersistError::Transport(error)),
    };
    *contacts = candidate;
    Ok(ContactUpdate {
        transport: applied,
        sync_warning,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use iroh::{EndpointAddr, SecretKey, TransportAddr};
    use tokio::sync::mpsc;

    use super::*;
    use crate::network::identity::peer_id_from_secret;

    #[derive(Default)]
    struct MemoryContactRepository {
        contacts: Mutex<Vec<Contact>>,
        fail_replace: Mutex<bool>,
        fail_parent_sync: bool,
    }

    impl ContactRepository for MemoryContactRepository {
        fn load(&self) -> Result<Vec<Contact>> {
            Ok(self.contacts.lock().expect("contacts lock").clone())
        }

        fn replace(&self, contacts: &[Contact]) -> Result<()> {
            if *self.fail_replace.lock().expect("fail flag lock") {
                anyhow::bail!("simulated replace failure");
            }
            *self.contacts.lock().expect("contacts lock") = contacts.to_vec();
            if self.fail_parent_sync {
                return Err(anyhow::Error::new(crate::storage::ParentSyncError(
                    std::io::Error::other("simulated parent sync failure"),
                ))
                .context("could not save friends.json"));
            }
            Ok(())
        }
    }

    /// In-memory relay configuration store for session tests.
    #[derive(Default)]
    struct MemoryRelayRepository {
        relays: Mutex<Vec<RelayServer>>,
    }

    impl RelayRepository for MemoryRelayRepository {
        fn load(&self) -> Result<Vec<RelayServer>> {
            Ok(self.relays.lock().expect("relays lock").clone())
        }

        fn replace(&self, relays: &[RelayServer]) -> Result<()> {
            *self.relays.lock().expect("relays lock") = relays.to_vec();
            Ok(())
        }
    }

    /// Builds a startup value for tests that do not care about relay config.
    /// Builds a startup value for tests that do not care about relay config.
    ///
    /// The relay set mirrors what production loads: the shipped relays, all
    /// enabled. A test that needs a different set builds its own startup so the
    /// difference is visible at the site that depends on it.
    fn startup_for_test<R>(
        secret: SecretKey,
        contacts: Vec<Contact>,
        repository: R,
    ) -> ChatSessionStartup<R>
    where
        R: ContactRepository + Send + Sync + 'static,
    {
        ChatSessionStartup {
            secret_key: secret,
            contacts,
            relays: crate::domain::relay::built_in_relays(),
            repository,
            relay_repository: Box::<MemoryRelayRepository>::default(),
            transport: ChatTransportConfig {
                dial_timeout: Duration::from_millis(100),
                ..Default::default()
            },
        }
    }

    /// Builds an equivalent startup with an explicit relay set and transport mode.
    fn startup_with_relays_for_test<R>(
        secret: SecretKey,
        relays: Vec<RelayServer>,
        repository: R,
        path_mode: IrohPathMode,
    ) -> ChatSessionStartup<R>
    where
        R: ContactRepository + Send + Sync + 'static,
    {
        ChatSessionStartup {
            relays,
            transport: ChatTransportConfig {
                path_mode,
                dial_timeout: Duration::from_millis(100),
                ..Default::default()
            },
            ..startup_for_test(secret, Vec::new(), repository)
        }
    }

    struct SessionFixture {
        bob_id: PeerId,
        effects: mpsc::Sender<UiEffect>,
        commands: std::sync::mpsc::Receiver<UiCommand>,
        session: ChatSession,
    }

    async fn started_session_for_test() -> ChatSession {
        let secret = SecretKey::from_bytes(&[61; 32]);
        let (_effect_tx, effect_rx) = mpsc::channel(8);
        let (command_tx, _command_rx) = std::sync::mpsc::channel();
        ChatSession::start(
            startup_for_test(secret, Vec::new(), MemoryContactRepository::default()),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap()
    }

    async fn session_with_contact() -> SessionFixture {
        let secret = SecretKey::from_bytes(&[62; 32]);
        let peer = peer_id_from_secret(&SecretKey::from_bytes(&[63; 32]));
        let contacts = vec![Contact::new(peer.clone())];
        let repository = MemoryContactRepository {
            contacts: Mutex::new(contacts.clone()),
            ..Default::default()
        };
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_for_test(secret, contacts, repository),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();
        SessionFixture {
            bob_id: peer,
            effects,
            commands,
            session,
        }
    }

    struct ConnectedPair {
        alice: SessionRuntime<MemoryContactRepository>,
        bob: ChatTransport,
        bob_client: ChatClient,
        _bob_incoming: mpsc::Receiver<IncomingText>,
        effects: mpsc::Sender<UiEffect>,
        commands: std::sync::mpsc::Receiver<UiCommand>,
        shutdown_tx: oneshot::Sender<()>,
    }

    async fn connected_sessions() -> ConnectedPair {
        let alice_secret = SecretKey::from_bytes(&[66; 32]);
        let bob_secret = SecretKey::from_bytes(&[67; 32]);
        let alice_id = peer_id_from_secret(&alice_secret);
        let bob_id = peer_id_from_secret(&bob_secret);

        let (bob_transport, bob_client, bob_incoming, _bob_connection_events) =
            ChatTransport::start_with_config(
                bob_secret,
                [],
                ChatTransportConfig {
                    dial_timeout: Duration::from_secs(5),
                    ..Default::default()
                },
                Vec::new(),
            )
            .await
            .unwrap();
        let (alice_transport, alice_client, alice_incoming, alice_connection_events) =
            ChatTransport::start_with_config(
                alice_secret.clone(),
                [],
                ChatTransportConfig {
                    dial_timeout: Duration::from_secs(5),
                    ..Default::default()
                },
                Vec::new(),
            )
            .await
            .unwrap();
        connect_routes(&alice_transport, &bob_transport).await;
        bob_transport
            .replace_contacts([alice_id.clone()])
            .await
            .unwrap();
        alice_transport
            .replace_contacts([bob_id.clone()])
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while alice_client.connection_state(&bob_id).await
            != Some(ContactConnectionState::Connected)
            || bob_client.connection_state(&alice_id).await
                != Some(ContactConnectionState::Connected)
        {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for connected bob"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (effects, effect_rx) = mpsc::channel(16);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let repository = MemoryContactRepository {
            contacts: Mutex::new(vec![Contact::new(bob_id.clone())]),
            ..Default::default()
        };
        let runtime = SessionRuntime {
            secret_key: alice_secret,
            transport: alice_transport,
            client: alice_client,
            incoming_rx: alice_incoming,
            connection_events_rx: alice_connection_events,
            effect_rx,
            command_tx,
            contacts: vec![Contact::new(bob_id.clone())],
            relays: Vec::new(),
            repository,
            relay_repository: Box::<MemoryRelayRepository>::default(),
            transport_config: ChatTransportConfig {
                dial_timeout: Duration::from_secs(5),
                ..Default::default()
            },
            shutdown_rx,
        };
        ConnectedPair {
            alice: runtime,
            bob: bob_transport,
            bob_client,
            _bob_incoming: bob_incoming,
            effects,
            commands,
            shutdown_tx,
        }
    }

    async fn connect_routes(alice: &ChatTransport, bob: &ChatTransport) {
        let alice_addr = direct_loopback_addr(alice).await;
        let bob_addr = direct_loopback_addr(bob).await;
        alice
            .install_test_route(bob.endpoint().id(), bob_addr)
            .await;
        bob.install_test_route(alice.endpoint().id(), alice_addr)
            .await;
    }

    async fn direct_loopback_addr(transport: &ChatTransport) -> EndpointAddr {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let mut addr = transport.endpoint().addr();
            addr.addrs.retain(|transport_addr| {
                matches!(
                    transport_addr,
                    TransportAddr::Ip(socket) if socket.ip().is_loopback()
                )
            });
            if addr.ip_addrs().next().is_some() {
                return addr;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for local direct addresses"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn recv_command(commands: &std::sync::mpsc::Receiver<UiCommand>) -> UiCommand {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            match commands.try_recv() {
                Ok(command) => return command,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "timed out waiting for UiCommand"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    panic!("command channel disconnected")
                }
            }
        }
    }

    async fn recv_non_connection_command(
        commands: &std::sync::mpsc::Receiver<UiCommand>,
    ) -> UiCommand {
        loop {
            let command = recv_command(commands).await;
            if !matches!(command, UiCommand::PeerConnectionStateChanged { .. }) {
                return command;
            }
        }
    }

    #[tokio::test]
    async fn session_shutdown_joins_the_background_transport_owner() {
        let session = started_session_for_test().await;
        session.shutdown().await.unwrap();
    }

    /// Relay URLs must be validated in the TUI and canonicalised in the session.
    #[test]
    fn relay_url_normalisation_accepts_valid_and_rejects_invalid_input() {
        assert_eq!(
            normalise_relay_url("  https://relay.example.test.  ").unwrap(),
            "https://relay.example.test./"
        );
        assert!(normalise_relay_url("").is_err());
        assert!(normalise_relay_url("   ").is_err());
        assert!(normalise_relay_url("not a url").is_err());
        for unsafe_url in [
            "https://name:private@relay.example.test/prefix",
            "https://relay.example.test/?token=private",
            "https://relay.example.test/#private",
            "file:///private",
        ] {
            let error = normalise_relay_url(unsafe_url).unwrap_err();
            assert!(!error.contains("private"));
        }
    }

    /// Changing the transport mode must rebuild the endpoint and report the
    /// mode the new endpoint was actually bound with.
    #[tokio::test]
    async fn transport_mode_change_rebuilds_and_reports_the_applied_mode() {
        let fixture = session_with_contact().await;

        fixture
            .effects
            .send(UiEffect::SetTransportMode(IrohPathMode::RelayOnly))
            .await
            .unwrap();

        let mut applied = false;
        let mut status = false;
        for _ in 0..8 {
            match recv_non_connection_command(&fixture.commands).await {
                UiCommand::TransportModeChanged(mode) => {
                    assert_eq!(mode, IrohPathMode::RelayOnly);
                    applied = true;
                }
                UiCommand::ShowStatus(message) => {
                    assert!(message.contains("Relay only"), "{message}");
                    status = true;
                }
                _ => {}
            }
            if applied && status {
                break;
            }
        }
        assert!(applied, "the applied transport mode must be reported");
        assert!(status, "the user must see which mode is active");

        fixture.session.shutdown().await.unwrap();
    }

    /// Requesting the mode that is already applied must not rebuild anything.
    #[tokio::test]
    async fn redundant_transport_mode_request_reports_no_change() {
        let fixture = session_with_contact().await;
        fixture
            .effects
            .send(UiEffect::SetTransportMode(IrohPathMode::Auto))
            .await
            .unwrap();

        let command = recv_non_connection_command(&fixture.commands).await;
        match command {
            UiCommand::ShowStatus(message) => assert!(message.contains("already"), "{message}"),
            other => panic!("expected a status, got {other:?}"),
        }

        fixture.session.shutdown().await.unwrap();
    }

    /// Adding a relay must persist it and publish the updated rows.
    #[tokio::test]
    async fn adding_a_relay_publishes_the_updated_configuration() {
        let fixture = session_with_contact().await;
        let added = "https://relay.example.test./".to_owned();
        fixture
            .effects
            .send(UiEffect::AddRelay {
                url: "https://relay.example.test.".to_owned(),
            })
            .await
            .unwrap();

        let mut published = None;
        for _ in 0..8 {
            if let UiCommand::RelaysReplaced(relays) =
                recv_non_connection_command(&fixture.commands).await
            {
                published = Some(relays);
                break;
            }
        }
        let relays = published.expect("relay rows must be republished");
        let row = relays
            .iter()
            .find(|relay| relay.url == added)
            .expect("the added relay must be published");
        assert!(row.enabled);
        assert_eq!(row.source, RelaySource::User);

        // Disabling one of several enabled relays must publish it as disabled.
        fixture
            .effects
            .send(UiEffect::SetRelayEnabled {
                url: added.clone(),
                enabled: false,
            })
            .await
            .unwrap();
        let mut disabled = None;
        for _ in 0..8 {
            if let UiCommand::RelaysReplaced(relays) =
                recv_non_connection_command(&fixture.commands).await
            {
                disabled = Some(relays);
                break;
            }
        }
        let relays = disabled.expect("relay rows must be republished");
        let row = relays
            .iter()
            .find(|relay| relay.url == added)
            .expect("the relay must stay listed while disabled");
        assert!(!row.enabled);

        fixture.session.shutdown().await.unwrap();
    }

    /// Removing a removable relay must drop it from the published rows.
    #[tokio::test]
    async fn removing_a_user_relay_publishes_the_shorter_list() {
        let secret = SecretKey::from_bytes(&[72; 32]);
        let built_in = RelayServer::new("https://built-in.example.test.", RelaySource::BuiltIn);
        let user_relay = RelayServer::new("https://relay.example.test.", RelaySource::User);
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_with_relays_for_test(
                secret,
                vec![built_in.clone(), user_relay.clone()],
                MemoryContactRepository::default(),
                IrohPathMode::Auto,
            ),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();

        effects
            .send(UiEffect::RemoveRelay {
                url: user_relay.url.clone(),
            })
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::RelaysReplaced(relays) => {
                assert_eq!(relays.len(), 1);
                assert_eq!(relays[0].url, built_in.url);
                assert_eq!(relays[0].source, RelaySource::BuiltIn);
            }
            other => panic!("expected republished relay rows, got {other:?}"),
        }

        session.shutdown().await.unwrap();
    }

    /// The shipped set must survive a removal request.
    #[tokio::test]
    async fn removing_a_built_in_relay_is_ignored() {
        let secret = SecretKey::from_bytes(&[76; 32]);
        let built_in = RelayServer::new("https://built-in.example.test.", RelaySource::BuiltIn);
        let other = RelayServer::new("https://other.example.test.", RelaySource::User);
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_with_relays_for_test(
                secret,
                vec![built_in.clone(), other],
                MemoryContactRepository::default(),
                IrohPathMode::Auto,
            ),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();

        effects
            .send(UiEffect::RemoveRelay {
                url: built_in.url.clone(),
            })
            .await
            .unwrap();

        // Only user relays are removable, so nothing changes and nothing is published.
        assert!(
            tokio::time::timeout(Duration::from_millis(200), recv_command(&commands))
                .await
                .is_err(),
            "removing a built-in relay must not change configuration"
        );

        session.shutdown().await.unwrap();
    }

    /// A relay change that would leave a relay-using mode with no relay is refused.
    #[tokio::test]
    async fn disabling_the_last_enabled_relay_is_refused_in_a_relay_using_mode() {
        let secret = SecretKey::from_bytes(&[73; 32]);
        let relay = RelayServer::new("https://relay.example.test.", RelaySource::User);
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_with_relays_for_test(
                secret,
                vec![relay.clone()],
                MemoryContactRepository::default(),
                IrohPathMode::Auto,
            ),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();

        effects
            .send(UiEffect::SetRelayEnabled {
                url: relay.url.clone(),
                enabled: false,
            })
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::ShowStatus(message) => {
                assert!(message.contains("last relay"), "{message}");
            }
            other => panic!("expected a refusal status, got {other:?}"),
        }

        session.shutdown().await.unwrap();
    }

    /// The same change is allowed when the transport does not use relays at all.
    #[tokio::test]
    async fn disabling_the_last_enabled_relay_is_allowed_in_direct_only_mode() {
        let secret = SecretKey::from_bytes(&[74; 32]);
        let relay = RelayServer::new("https://relay.example.test.", RelaySource::User);
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_with_relays_for_test(
                secret,
                vec![relay.clone()],
                MemoryContactRepository::default(),
                IrohPathMode::DirectOnly,
            ),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();

        effects
            .send(UiEffect::SetRelayEnabled {
                url: relay.url.clone(),
                enabled: false,
            })
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::RelaysReplaced(relays) => {
                assert_eq!(relays.len(), 1);
                assert!(!relays[0].enabled);
            }
            other => panic!("expected republished relay rows, got {other:?}"),
        }

        session.shutdown().await.unwrap();
    }

    /// Switching to a relay-using mode with every relay disabled is refused.
    #[tokio::test]
    async fn enabling_a_relay_using_mode_without_relays_is_refused() {
        let secret = SecretKey::from_bytes(&[75; 32]);
        let relay = RelayServer {
            enabled: false,
            ..RelayServer::new("https://relay.example.test.", RelaySource::User)
        };
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_with_relays_for_test(
                secret,
                vec![relay],
                MemoryContactRepository::default(),
                IrohPathMode::DirectOnly,
            ),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();

        effects
            .send(UiEffect::SetTransportMode(IrohPathMode::Auto))
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::ShowStatus(message) => {
                assert!(message.contains("enable a relay first"), "{message}");
            }
            other => panic!("expected a refusal status, got {other:?}"),
        }

        session.shutdown().await.unwrap();
    }

    /// An unusable relay URL must be rejected before it reaches configuration.
    #[tokio::test]
    async fn invalid_relay_url_is_reported_without_changing_configuration() {
        let fixture = session_with_contact().await;
        fixture
            .effects
            .send(UiEffect::AddRelay {
                url: "not a relay".to_owned(),
            })
            .await
            .unwrap();

        let command = recv_non_connection_command(&fixture.commands).await;
        match command {
            UiCommand::ShowStatus(message) => {
                assert!(message.contains("Invalid relay URL"), "{message}");
            }
            other => panic!("expected an invalid-URL status, got {other:?}"),
        }

        fixture.session.shutdown().await.unwrap();
    }

    #[test]
    fn missing_or_invalid_receipts_do_not_prove_non_delivery() {
        for error in [
            DeliveryError::TimedOut,
            DeliveryError::Transport("stream reset".into()),
            DeliveryError::PathStalled,
            DeliveryError::ProtocolViolation,
            DeliveryError::ShutDown,
            DeliveryError::NotAContact,
        ] {
            assert_eq!(
                map_delivery(Err(error.clone())),
                DeliveryState::Unconfirmed,
                "{error}"
            );
        }
        assert_eq!(
            map_delivery(Err(DeliveryError::Rejected(
                crate::protocol::RejectionCode::UnknownContact
            ))),
            DeliveryState::Rejected
        );
        assert_eq!(
            map_delivery(Err(DeliveryError::PeerNotConnected)),
            DeliveryState::Failed
        );
    }

    #[tokio::test]
    async fn accepted_send_emits_pending_then_delivered_for_the_same_message() {
        let fixture = connected_sessions().await;
        let bob_id = fixture.alice.contacts[0].peer_id().clone();
        let session = ChatSession {
            shutdown_tx: fixture.shutdown_tx,
            join: tokio::spawn(fixture.alice.run()),
        };
        fixture
            .effects
            .send(UiEffect::SendText {
                peer_id: bob_id,
                body: "hello".into(),
            })
            .await
            .unwrap();
        assert!(matches!(
            recv_non_connection_command(&fixture.commands).await,
            UiCommand::OutgoingQueued { .. }
        ));
        let settled = recv_non_connection_command(&fixture.commands).await;
        assert!(
            matches!(
                settled,
                UiCommand::OutgoingSettled {
                    delivery: DeliveryState::Delivered,
                    ..
                }
            ),
            "unexpected settlement: {settled:?}"
        );
        session.shutdown().await.unwrap();
        fixture.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn cleanup_warning_names_both_the_applied_mode_and_the_failure() {
        let pair = connected_sessions().await;
        pair.alice
            .report_applied_transport(AppliedTransport::PreviousShutdownFailed(
                ChatStartError::Shutdown("watcher failed".into()),
            ));
        let UiCommand::ShowStatus(message) = pair.commands.try_recv().unwrap() else {
            panic!("expected a transport warning");
        };
        assert!(
            message.contains(pair.alice.transport_config.path_mode.display_label()),
            "{message}"
        );
        assert!(message.contains("watcher failed"), "{message}");
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn mode_switch_preserves_acknowledged_incoming_text_waiting_for_the_ui() {
        let mut pair = connected_sessions().await;
        let alice_id = peer_id_from_secret(&pair.alice.secret_key);
        let receipt = pair
            .bob_client
            .send_text(alice_id, "before swap")
            .await
            .unwrap()
            .wait()
            .await
            .unwrap();
        pair.alice
            .set_transport_mode(IrohPathMode::DirectOnly)
            .await;
        let commands = pair.commands.try_iter().collect::<Vec<_>>();
        assert!(commands.iter().any(|command| matches!(
            command,
            UiCommand::TransportModeChanged(IrohPathMode::DirectOnly)
        )));
        let messages = commands
            .iter()
            .filter_map(|command| match command {
                UiCommand::IncomingMessage {
                    message_id, body, ..
                } => Some((*message_id, body.as_str())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(messages, [(receipt.message_id, "before swap")]);
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn send_to_removed_contact_persists_first_then_keeps_draft_via_send_rejected() {
        let fixture = session_with_contact().await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            match recv_command(&fixture.commands).await {
                UiCommand::PeerConnectionStateChanged {
                    state: ContactConnectionState::NotConnected,
                    ..
                } => break,
                UiCommand::PeerConnectionStateChanged { .. } => {}
                other => panic!("unexpected command while waiting for dial settle: {other:?}"),
            }
            assert!(tokio::time::Instant::now() < deadline);
        }
        fixture
            .effects
            .send(UiEffect::RemoveContact(fixture.bob_id.clone()))
            .await
            .unwrap();
        assert!(matches!(
            recv_non_connection_command(&fixture.commands).await,
            UiCommand::ContactRemoved(_)
        ));
        fixture
            .effects
            .send(UiEffect::SendText {
                peer_id: fixture.bob_id.clone(),
                body: "hello".into(),
            })
            .await
            .unwrap();
        assert_eq!(
            recv_non_connection_command(&fixture.commands).await,
            UiCommand::SendRejected {
                peer_id: fixture.bob_id.clone(),
                message: "Contact is not available".to_owned(),
            }
        );
        assert!(matches!(
            fixture.commands.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
                | Ok(UiCommand::PeerConnectionStateChanged { .. })
        ));
        fixture.session.shutdown().await.unwrap();
    }

    #[test]
    fn contact_candidates_do_not_mutate_the_in_memory_list_before_persisting() {
        let alice = peer_id_from_secret(&SecretKey::from_bytes(&[74; 32]));
        let bob = peer_id_from_secret(&SecretKey::from_bytes(&[75; 32]));
        let carol = peer_id_from_secret(&SecretKey::from_bytes(&[76; 32]));
        let contacts = vec![Contact::new(alice.clone()), Contact::new(bob.clone())];

        let add_candidate = add_contact_candidate(&contacts, &carol).expect("add candidate");
        assert_eq!(
            contacts,
            vec![Contact::new(alice.clone()), Contact::new(bob.clone())]
        );
        assert_eq!(
            add_candidate,
            vec![
                Contact::new(alice.clone()),
                Contact::new(bob.clone()),
                Contact::new(carol.clone()),
            ]
        );
        assert!(add_contact_candidate(&contacts, &alice).is_none());

        let (removed, remove_candidate) =
            remove_contact_candidate(&contacts, &alice).expect("remove candidate");
        assert_eq!(removed.peer_id(), &alice);
        assert_eq!(
            contacts,
            vec![Contact::new(alice.clone()), Contact::new(bob.clone())]
        );
        assert_eq!(remove_candidate, vec![Contact::new(bob.clone())]);
        assert!(remove_contact_candidate(&contacts, &carol).is_none());
    }

    #[tokio::test]
    async fn revoked_contact_stays_revoked_after_parent_sync_failure() {
        let mut pair = connected_sessions().await;
        let peer = pair.alice.contacts[0].peer_id().clone();
        *pair.alice.repository.fail_replace.lock().unwrap() = true;
        pair.alice.remove_contact(peer.clone()).await;
        assert!(
            matches!(pair.commands.try_recv(),Ok(UiCommand::ShowStatus(message)) if message.contains("simulated replace failure"))
        );
        assert_eq!(
            pair.alice.client.connection_state(&peer).await,
            Some(ContactConnectionState::Connected)
        );
        *pair.alice.repository.fail_replace.lock().unwrap() = false;
        pair.alice.repository.fail_parent_sync = true;
        pair.alice.remove_contact(peer.clone()).await;
        assert_eq!(
            pair.commands.try_recv().unwrap(),
            UiCommand::ContactRemoved(peer.clone())
        );
        assert!(
            matches!(pair.commands.try_recv(),Ok(UiCommand::ShowStatus(message)) if message.contains("simulated parent sync failure"))
        );
        assert!(pair.alice.repository.load().unwrap().is_empty());
        assert!(pair.alice.contacts.is_empty());
        assert_eq!(pair.alice.client.connection_state(&peer).await, None);
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn signed_grant_can_be_removed_during_dial_and_stays_removed_on_reload() {
        use crate::{invitation::test_roster, storage::friends::FriendRepository};
        let directory = tempfile::tempdir().unwrap();
        let secret = SecretKey::generate();
        let own = peer_id_from_secret(&secret);
        let local = crate::domain::identity::AccountId::from_public_key(
            nostr::key::Keys::generate().public_key(),
        )
        .unwrap();
        let repository = || FriendRepository::new(directory.path(), local, own.clone());
        let primary = SecretKey::generate();
        let primary_id = peer_id_from_secret(&primary);
        let device = SecretKey::generate();
        let peer = peer_id_from_secret(&device);
        repository()
            .accept(
                test_roster(
                    &nostr::key::Keys::generate(),
                    &[&primary, &device],
                    &[],
                    nostr::types::Timestamp::now().as_secs(),
                ),
                |_, _| Ok(()),
            )
            .unwrap();
        let mut startup = startup_for_test(secret, repository().load().unwrap(), repository());
        startup.transport.dial_timeout = Duration::from_secs(5);
        let (effects, rx) = mpsc::channel(8);
        let (tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(startup, rx, tx).await.unwrap();
        let mut dialing = Vec::new();
        for _ in 0..2 {
            let UiCommand::PeerConnectionStateChanged {
                peer_id,
                state: ContactConnectionState::Connecting,
                ..
            } = recv_command(&commands).await
            else {
                panic!("expected a dial for each approved device")
            };
            dialing.push(peer_id);
        }
        assert!(dialing.contains(&peer) && dialing.contains(&primary_id));
        effects
            .send(UiEffect::RemoveContact(peer.clone()))
            .await
            .unwrap();
        assert_eq!(
            recv_non_connection_command(&commands).await,
            UiCommand::ContactRemoved(peer.clone())
        );
        effects
            .send(UiEffect::SendText {
                peer_id: peer.clone(),
                body: "denied".into(),
            })
            .await
            .unwrap();
        assert!(
            matches!(recv_non_connection_command(&commands).await,UiCommand::SendRejected{peer_id,..} if peer_id==peer)
        );
        session.shutdown().await.unwrap();
        let remaining = repository().load().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].peer_id(), &primary_id);
    }

    #[tokio::test]
    async fn removed_contact_stays_revoked_after_session_cleanup_failure() {
        let mut pair = connected_sessions().await;
        let peer = pair.alice.contacts[0].peer_id().clone();
        pair.alice
            .transport
            .abort_session_for_test(pair.bob.endpoint().id())
            .await;
        pair.alice.remove_contact(peer.clone()).await;
        assert!(pair.alice.repository.load().unwrap().is_empty());
        assert!(pair.alice.contacts.is_empty());
        assert_eq!(
            pair.commands.try_recv().unwrap(),
            UiCommand::ContactRemoved(peer.clone())
        );
        assert!(
            matches!(pair.commands.try_recv(), Ok(UiCommand::ShowStatus(message)) if message.contains("cleanup failed"))
        );
        pair.alice.rebuild_transport().await.unwrap();
        assert_eq!(pair.alice.client.connection_state(&peer).await, None);
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn persist_contact_writes_before_returning_added() {
        let secret = SecretKey::from_bytes(&[68; 32]);
        let peer = peer_id_from_secret(&SecretKey::from_bytes(&[69; 32]));
        let repository = MemoryContactRepository::default();
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_for_test(secret, Vec::new(), repository),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();
        effects
            .send(UiEffect::PersistContact(peer.clone()))
            .await
            .unwrap();
        assert_eq!(
            recv_non_connection_command(&commands).await,
            UiCommand::ContactAdded({
                let mut contact = ContactView::from_peer_id(peer);
                contact.connection_state = ContactConnectionState::Connecting;
                contact
            })
        );
        session.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn failed_persist_does_not_claim_contact_was_added() {
        let secret = SecretKey::from_bytes(&[70; 32]);
        let repository = MemoryContactRepository {
            fail_replace: Mutex::new(true),
            ..Default::default()
        };
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_for_test(secret, Vec::new(), repository),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();
        effects
            .send(UiEffect::PersistContact(peer_id_from_secret(
                &SecretKey::from_bytes(&[71; 32]),
            )))
            .await
            .unwrap();
        match recv_command(&commands).await {
            UiCommand::ShowStatus(message) => {
                assert!(message.contains("Could not save contact"));
            }
            other => panic!("expected status, got {other:?}"),
        }
        session.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn duplicate_persist_returns_already_exists_without_rewriting() {
        let secret = SecretKey::from_bytes(&[72; 32]);
        let peer = peer_id_from_secret(&SecretKey::from_bytes(&[73; 32]));
        let repository = MemoryContactRepository {
            contacts: Mutex::new(vec![Contact::new(peer.clone())]),
            ..Default::default()
        };
        let (effects, effect_rx) = mpsc::channel(8);
        let (command_tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(
            startup_for_test(secret, vec![Contact::new(peer.clone())], repository),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();
        effects
            .send(UiEffect::PersistContact(peer.clone()))
            .await
            .unwrap();
        assert_eq!(
            recv_non_connection_command(&commands).await,
            UiCommand::ContactAlreadyExists(peer)
        );
        session.shutdown().await.unwrap();
    }
}
