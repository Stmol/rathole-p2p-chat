//! Bridge between TUI effects, persisted contacts, relay configuration, and the
//! live chat transport.
//!
//! [`ChatSession`] owns one background [`SessionRuntime`] task. The runtime
//! serializes contact and relay persistence, transport rebuilds, and UI effects
//! while forwarding incoming messages and connection observations back to the
//! TUI as commands.

pub(super) mod contacts;
mod friend;
mod profile;
mod settings;
use super::contacts::WriteFailure as PersistError;
use crate::storage::sqlite::Edit as ContactEdit;
use contacts::{ContactRepository, Contacts};
use settings::Edit;

use std::time::Instant;

use anyhow::Result;
use iroh::SecretKey;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

use crate::{
    domain::{
        contact::{ContactId, Grant},
        identity::PeerId,
        relay::SettingsRevision,
    },
    logging::{self, LogFields},
    network::chat::{
        ChatClient, ChatStartError, ChatTransport, ChatTransportConfig, DeliveryError,
        DeliveryReceipt, IncomingText, IrohPathMode, PeerConnectionEvent, relay_urls_from_servers,
    },
    storage::settings::SettingsStore,
    tui::{DeliveryState, UiCommand, UiEffect},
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
    pub(crate) contacts: Contacts,
    pub(crate) repository: R,
    pub(crate) settings: SettingsStore,
    pub(crate) temporary_mode: bool,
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
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let runtime = startup.bind(effect_rx, command_tx, shutdown_rx).await?;
        let join = tokio::spawn(runtime.run());
        logging::log_event("session", "chat_session_started", LogFields::default());
        Ok(Self { shutdown_tx, join })
    }
}

impl<R: ContactRepository> ChatSessionStartup<R> {
    async fn bind(
        self,
        effect_rx: mpsc::Receiver<UiEffect>,
        command_tx: std::sync::mpsc::Sender<UiCommand>,
        shutdown_rx: oneshot::Receiver<()>,
    ) -> Result<SessionRuntime<R>> {
        let ChatSessionStartup {
            secret_key,
            contacts,
            repository,
            settings,
            temporary_mode,
            transport: config,
        } = self;
        let relays = settings.settings().relays();
        logging::log_event(
            "session",
            "chat_session_start_requested",
            LogFields::default()
                .contacts(contacts.len())
                .detail("path_mode", config.path_mode.as_str())
                .detail("relay_count", relays.len().to_string()),
        );
        let peer_ids = contacts.peers();
        let relay_urls = relay_urls_from_servers(relays).map_err(|error| {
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
        Ok(SessionRuntime {
            settings_revision: SettingsRevision::default(),
            friend: friend::FriendSession::default(),
            profile: profile::ProfileSession::new(repository.has_publication()?),
            completions: tokio::task::JoinSet::new(),
            secret_key,
            transport,
            client,
            incoming_rx,
            connection_events_rx,
            effect_rx,
            command_tx,
            contacts,
            repository,
            settings,
            temporary_mode,
            blocked: None,
            #[cfg(test)]
            fail_bind: false,
            transport_config: config,
            shutdown_rx,
        })
    }
}

impl ChatSession {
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
    settings_revision: SettingsRevision,
    friend: friend::FriendSession,
    profile: profile::ProfileSession,
    completions: tokio::task::JoinSet<Settlement>,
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
    contacts: Contacts,
    repository: R,
    settings: SettingsStore,
    temporary_mode: bool,
    /// Repeated attempts must show why settings may differ from the live endpoint.
    blocked: Option<String>,
    #[cfg(test)]
    fail_bind: bool,
    /// Transport configuration currently applied to the live endpoint.
    transport_config: ChatTransportConfig,
    /// One-shot shutdown receiver for the runtime loop.
    shutdown_rx: oneshot::Receiver<()>,
}

struct Settlement {
    peer: PeerId,
    grant: Grant,
    message_id: crate::protocol::MessageId,
    delivery: DeliveryState,
    started: Instant,
}

enum Control {
    Shutdown,
    Effect(UiEffect),
    Profile(profile::Event),
    Search(
        (
            crate::domain::friend::FriendId,
            Result<super::discovery::lookup::Completion>,
        ),
    ),
}

impl<R: ContactRepository> SessionRuntime<R> {
    /// Selects over shutdown, transport input, connection events, and UI effects.
    ///
    /// When the loop ends, transport shutdown is awaited before the result is
    /// returned, so the application never leaves the endpoint owner detached.
    async fn run(mut self) -> Result<()> {
        logging::log_event("session", "session_runtime_started", LogFields::default());
        let outcome = loop {
            tokio::select! {
                // A queued cancellation wins over a simultaneously ready
                // search or Profile result without prioritising UI over chat.
                control = async {
                    tokio::select! {
                        biased;
                        _ = &mut self.shutdown_rx => Control::Shutdown,
                        Some(effect) = self.effect_rx.recv() => Control::Effect(effect),
                        event = self.friend.next() => Control::Search(event),
                        event = self.profile.next() => Control::Profile(event),
                    }
                } => {
                    let result = match control {
                        Control::Shutdown => break match self.blocked.take() {
                            Some(reason) => Err(anyhow::Error::msg(reason)),
                            None => Ok(()),
                        },
                        Control::Effect(effect) => self.handle_effect(effect).await,
                        Control::Search(event) => self.complete_friend(event),
                        Control::Profile(event) => self.handle_profile_event(event),
                    };
                    if let Err(error) = result { break Err(error); }
                }
                Some(incoming) = self.incoming_rx.recv() => self.publish_incoming(incoming),
                Some(result) = self.completions.join_next() => match result {
                    Ok(outcome) => self.settle(outcome),
                    Err(error) => break Err(error.into()),
                },
                Some(event) = self.connection_events_rx.recv() => {
                    self.handle_connection_event(event);
                }
            }
        };
        logging::log_event("session", "session_runtime_stopping", LogFields::default());
        drop(self.friend);
        self.profile.shutdown().await;
        let result = match (outcome, self.transport.shutdown().await) {
            (outcome, Ok(())) => outcome,
            (Ok(()), Err(error)) => Err(error.into()),
            (Err(error), Err(cleanup)) => {
                Err(error.context(format!("Transport shutdown also failed: {cleanup}")))
            }
        };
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
            contact_id: incoming.grant.contact,
            message_id: incoming.message_id,
            sent_at_unix_ms: incoming.sent_at_unix_ms,
            body: incoming.body,
        });
    }

    fn handle_connection_event(&mut self, event: PeerConnectionEvent) {
        if self.contacts.observe(event) {
            self.publish_contacts();
        }
    }

    fn publish_contacts(&self) {
        self.emit(UiCommand::ContactsReplaced(self.contacts.views()));
    }

    async fn handle_effect(&mut self, effect: UiEffect) -> Result<()> {
        log_ui_effect(&effect);
        match effect {
            UiEffect::Friend(intent) => self.handle_friend(intent).await?,
            UiEffect::PersistContact(peer) => {
                if let Some(grant) = self.contacts.owner(&peer) {
                    self.emit(UiCommand::ContactAlreadyExists(grant.contact));
                } else {
                    self.edit_contacts(ContactEdit::Add(peer)).await?;
                }
            }
            UiEffect::RemoveContact(id) => {
                match self.contacts.check_removal(&self.client, id).await {
                    Ok(()) => self.edit_contacts(ContactEdit::RemoveContact(id)).await?,
                    Err(reason) => self.emit(UiCommand::ShowStatus(reason.into())),
                }
            }
            UiEffect::RemoveDevice(grant) => {
                if self.contacts.verified_device(grant) {
                    self.edit_contacts(ContactEdit::Remove(grant.id)).await?;
                } else {
                    self.emit(UiCommand::ShowStatus("Device permission changed".into()));
                }
            }
            UiEffect::RetryContact(grant) => self.retry_contact(grant).await,
            UiEffect::SetTransportMode { revision, mode } => {
                self.edit_settings(revision, Edit::Mode(mode)).await?
            }
            UiEffect::EditIroh { revision, edit } => {
                self.edit_settings(revision, Edit::Iroh(edit)).await?
            }
            UiEffect::EditNostr { revision, edit } => {
                self.edit_settings(revision, Edit::Nostr(edit)).await?
            }
            UiEffect::Profile(intent) => self.handle_profile(intent)?,
            UiEffect::CopyText(text) => {
                let command = match self.profile.copy(text) {
                    Ok(()) => UiCommand::ShowStatus("Peer ID copied".to_owned()),
                    Err(_) => UiCommand::ShowStatus("Could not copy peer ID".into()),
                };
                self.emit(command);
            }
            UiEffect::SendText { contact_id, body } => {
                self.send_text(contact_id, body).await;
            }
        }
        Ok(())
    }

    fn emit(&self, command: UiCommand) {
        emit_command(&self.command_tx, command);
    }

    async fn send_text(&mut self, contact_id: ContactId, body: String) {
        let Some((peer, grant)) = self.contacts.destination(&self.client, contact_id).await else {
            let error = if self.contacts.contains(contact_id) {
                DeliveryError::PeerNotConnected
            } else {
                DeliveryError::NotAContact
            };
            self.emit(UiCommand::SendRejected {
                contact_id,
                message: send_error_message(&error).into(),
            });
            return;
        };
        let request_started = Instant::now();
        match self
            .client
            .send_text(peer.clone(), grant, body.clone())
            .await
        {
            Ok(handle) => {
                let message_id = handle.message_id;
                let sent_at_unix_ms = handle.sent_at_unix_ms;
                assert_eq!(handle.grant, grant);
                assert_eq!(handle.peer_id, peer);
                logging::log_event(
                    "session",
                    "message_queue_admitted",
                    LogFields::default()
                        .peer(&peer)
                        .message(&message_id)
                        .body_bytes(body.len())
                        .sent_at(sent_at_unix_ms)
                        .duration(elapsed_ms(request_started)),
                );
                self.emit(UiCommand::OutgoingQueued {
                    contact_id,
                    message_id,
                    sent_at_unix_ms,
                    body,
                });
                self.completions.spawn(async move {
                    let delivery = map_delivery(message_id, handle.wait().await);
                    Settlement {
                        peer,
                        grant,
                        message_id,
                        delivery,
                        started: request_started,
                    }
                });
            }
            Err(error) => {
                logging::log_warn(
                    "session",
                    "message_send_rejected",
                    LogFields::default()
                        .peer(&peer)
                        .error(&error)
                        .duration(elapsed_ms(request_started)),
                );
                self.emit(UiCommand::SendRejected {
                    contact_id,
                    message: send_error_message(&error).into(),
                });
            }
        }
    }

    fn settle(&mut self, outcome: Settlement) {
        let Settlement {
            peer,
            grant,
            message_id,
            delivery,
            started,
        } = outcome;
        logging::log_event(
            "session",
            "message_delivery_settled",
            LogFields::default()
                .peer(&peer)
                .message(&message_id)
                .status(delivery.as_str())
                .duration(elapsed_ms(started)),
        );
        if self.contacts.peer(grant) == Some(&peer) {
            self.contacts.settle(&peer, grant, delivery);
            self.publish_contacts();
        }
        self.emit(UiCommand::OutgoingSettled {
            contact_id: grant.contact,
            message_id,
            delivery,
        });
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
    async fn rebuild_transport(
        &mut self,
        mode: IrohPathMode,
    ) -> Result<AppliedTransport, ChatStartError> {
        let config = ChatTransportConfig {
            path_mode: mode,
            ..self.transport_config
        };
        #[cfg(test)]
        if self.fail_bind {
            return Err(ChatStartError::Bind("injected bind failure".into()));
        }
        let peer_ids = self.contacts.peers();
        let relay_urls = relay_urls_from_servers(self.settings.settings().relays())?;
        logging::log_event(
            "session",
            "transport_rebuild_requested",
            LogFields::default()
                .detail("path_mode", mode.as_str())
                .detail("relay_count", relay_urls.len().to_string()),
        );
        let (transport, client, incoming_rx, connection_events_rx) =
            ChatTransport::start_with_config(self.secret_key.clone(), peer_ids, config, relay_urls)
                .await?;
        self.transport_config = config;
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
        self.contacts.reset_connections();
        if self.contacts.len() > 0 {
            self.publish_contacts();
        }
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

    /// Requests recovery even if a primary still exists. Connection events
    /// report the outcome separately from acceptance of the request.
    async fn retry_contact(&self, grant: Grant) {
        let Some(peer_id) = self.contacts.peer(grant) else {
            self.emit(UiCommand::ShowStatus("Device permission changed".into()));
            return;
        };
        match self.client.request_dial(peer_id, grant).await {
            Ok(()) => self.emit(UiCommand::ShowStatus("Reconnect requested".to_owned())),
            Err(error) => {
                logging::log_warn(
                    "session",
                    "contact_reconnect_rejected",
                    LogFields::default().peer(peer_id).error(&error),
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

    async fn edit_contacts(&mut self, edit: ContactEdit) -> Result<()> {
        let added = match &edit {
            ContactEdit::Add(peer) => Some(peer.clone()),
            _ => None,
        };
        match replace_contacts(
            &self.transport,
            &mut self.repository,
            &mut self.contacts,
            |repository| repository.apply(edit),
        )
        .await
        {
            Ok(applied) => {
                self.invalidate_friend("Contacts changed. Search again");
                self.publish_contacts();
                if let Some(peer) = added {
                    let grant = self
                        .contacts
                        .owner(&peer)
                        .expect("committed addition must have a grant");
                    self.emit(UiCommand::ContactAdded(grant.contact));
                }
                let warnings = applied.warnings(|error| {
                    format!(
                        "Verified saved change after write error: {}",
                        contact_write_error(error)
                    )
                });
                if !warnings.is_empty() {
                    self.emit(UiCommand::ShowStatus(format!(
                        "Contacts updated. {}",
                        warnings.join(" ")
                    )));
                }
            }
            Err(PersistError::Unchanged(error)) => {
                let action = if added.is_some() { "save" } else { "remove" };
                logging::log_warn(
                    "session",
                    "contact_edit_failed",
                    LogFields::default().error(&error),
                );
                self.emit(UiCommand::ShowStatus(format!(
                    "Could not {action} contact: {}",
                    contact_write_error(&error)
                )));
            }
            Err(PersistError::Stop(error)) => return Err(error),
        }
        Ok(())
    }
}

impl ContactUpdate {
    fn warnings(self, describe_write: impl FnOnce(&anyhow::Error) -> String) -> Vec<String> {
        let mut warnings = Vec::new();
        if let Some(error) = self.write_warning {
            logging::log_warn("session", "contact_write_reconciled", LogFields::default());
            warnings.push(describe_write(&error));
        }
        if let AppliedTransport::PreviousShutdownFailed(_) = self.transport {
            logging::log_warn("session", "contact_cleanup_failed", LogFields::default());
            warnings.push(
                "Previous session cleanup failed. Updated permissions remain in force".into(),
            );
        }
        warnings
    }
}

fn emit_command(command_tx: &std::sync::mpsc::Sender<UiCommand>, command: UiCommand) {
    log_ui_command(&command);
    if command_tx.send(command).is_err() {
        logging::log_warn("session", "ui_command_dropped", LogFields::default());
    }
}

fn map_delivery(
    expected: crate::protocol::MessageId,
    result: Result<DeliveryReceipt, DeliveryError>,
) -> DeliveryState {
    match result {
        Ok(receipt) if receipt.message_id != expected => DeliveryState::Unconfirmed,
        Ok(_) => DeliveryState::Delivered,
        Err(DeliveryError::Rejected(crate::protocol::RejectionCode::UnknownContact)) => {
            DeliveryState::UnknownContact
        }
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
        UiEffect::Friend(_) => ("ui_effect_friend", LogFields::default()),
        UiEffect::Profile(_) => ("ui_effect_profile", LogFields::default()),
        UiEffect::PersistContact(peer_id) => (
            "ui_effect_persist_contact",
            LogFields::default().peer(peer_id),
        ),
        UiEffect::RemoveContact(_) => ("ui_effect_remove_contact", LogFields::default()),
        UiEffect::RemoveDevice(_) => ("ui_effect_remove_device", LogFields::default()),
        UiEffect::RetryContact(_) => ("ui_effect_retry_contact", LogFields::default()),
        UiEffect::SetTransportMode { mode, .. } => (
            "ui_effect_set_transport_mode",
            LogFields::default().detail("path_mode", mode.as_str()),
        ),
        UiEffect::EditIroh { .. } => ("ui_effect_edit_iroh", LogFields::default()),
        UiEffect::EditNostr { .. } => ("ui_effect_edit_nostr", LogFields::default()),
        UiEffect::CopyText(text) => (
            "ui_effect_copy_text",
            LogFields::default().detail("text_bytes", text.len().to_string()),
        ),
        UiEffect::SendText { body, .. } => (
            "ui_effect_send_text",
            LogFields::default().body_bytes(body.len()),
        ),
    };
    logging::log_event("session", event, fields);
}

fn log_ui_command(command: &UiCommand) {
    let (event, fields) = match command {
        UiCommand::Friend(_) => ("ui_command_friend", LogFields::default()),
        UiCommand::Profile(_) => ("ui_command_profile", LogFields::default()),
        UiCommand::ContactAdded(_) => ("ui_command_contact_added", LogFields::default()),
        UiCommand::ContactAlreadyExists(_) => {
            ("ui_command_contact_already_exists", LogFields::default())
        }
        UiCommand::ContactsReplaced(rows) => (
            "ui_command_contacts_replaced",
            LogFields::default().contacts(rows.len()),
        ),
        UiCommand::OutgoingQueued {
            message_id,
            body,
            sent_at_unix_ms,
            ..
        } => (
            "ui_command_outgoing_queued",
            LogFields::default()
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
        ),
        UiCommand::OutgoingSettled {
            message_id,
            delivery,
            ..
        } => (
            "ui_command_outgoing_settled",
            LogFields::default()
                .message(message_id)
                .status(delivery.as_str()),
        ),
        UiCommand::SendRejected { message, .. } => (
            "ui_command_send_rejected",
            LogFields::default().detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::IncomingMessage {
            message_id,
            body,
            sent_at_unix_ms,
            ..
        } => (
            "ui_command_incoming_message",
            LogFields::default()
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
        ),
        UiCommand::SettingsBlocked(message) => (
            "ui_command_settings_blocked",
            LogFields::default().detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::SettingsError(message) => (
            "ui_command_settings_error",
            LogFields::default().detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::ShowStatus(message) => (
            "ui_command_show_status",
            LogFields::default().detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::SettingsApplied { relays, .. } => (
            "ui_command_settings_applied",
            LogFields::default().detail("relay_count", relays.len().to_string()),
        ),
        UiCommand::ClearChat(_) => ("ui_command_clear_chat", LogFields::default()),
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

fn contact_write_error(error: &anyhow::Error) -> String {
    format!("{error:#}").replace(char::is_control, "�")
}

struct ContactUpdate {
    transport: AppliedTransport,
    write_warning: Option<anyhow::Error>,
}

async fn replace_contacts<R: ContactRepository>(
    transport: &ChatTransport,
    repository: &mut R,
    contacts: &mut Contacts,
    edit: impl FnOnce(&mut R) -> Result<(Contacts, Option<anyhow::Error>), PersistError>,
) -> Result<ContactUpdate, PersistError> {
    let (result, cleanup) = transport
        .edit_contacts(|| {
            let result = edit(repository);
            let peers = match &result {
                Ok((committed, _)) => committed.peers(),
                Err(PersistError::Unchanged(_)) => contacts.peers(),
                Err(PersistError::Stop(_)) => Vec::new(),
            };
            (result, peers)
        })
        .await
        .map_err(|error| PersistError::Stop(error.into()))?;
    let (candidate, write_warning) = match (result, &cleanup) {
        (Err(PersistError::Stop(error)), Err(cleanup)) => {
            return Err(PersistError::Stop(
                error.context(format!("Chat isolation cleanup failed: {cleanup}")),
            ));
        }
        (result, _) => result?,
    };
    let applied = match cleanup {
        Ok(()) => AppliedTransport::Clean,
        Err(error @ ChatStartError::Shutdown(_)) => AppliedTransport::PreviousShutdownFailed(error),
        Err(error) => {
            return Err(PersistError::Stop(anyhow::Error::new(error).context(
                "Chat stopped. Contacts saved but live permissions could not be updated",
            )));
        }
    };
    contacts.replace(candidate);
    Ok(ContactUpdate {
        transport: applied,
        write_warning,
    })
}

#[cfg(test)]
mod tests {
    mod configuration;
    mod routing;
    use configuration::visible_settings;
    use std::sync::Mutex;
    use std::time::Duration;

    use iroh::{EndpointAddr, SecretKey, TransportAddr};
    use tokio::sync::mpsc;

    use super::*;
    use crate::{
        application::contacts::ContactBook,
        domain::{
            connection::ContactConnectionState,
            contact::{Contact, GrantId},
            relay::{IrohEdit, RelayServer, RelaySource},
        },
        network::identity::peer_id_from_secret,
        storage::{ProfileLock, StorageProfile, settings::SettingsPaths},
    };

    fn initial_mode(mode: IrohPathMode) -> UiEffect {
        UiEffect::SetTransportMode {
            revision: SettingsRevision::default(),
            mode,
        }
    }

    fn initial_iroh(edit: IrohEdit) -> UiEffect {
        UiEffect::EditIroh {
            revision: SettingsRevision::default(),
            edit,
        }
    }

    fn grant() -> Grant {
        Grant {
            contact: ContactId::new(1).unwrap(),
            id: GrantId::new(1).unwrap(),
        }
    }

    fn independent(contacts: &[Contact]) -> Contacts {
        match contacts {
            [] => Contacts::default(),
            [only] => contacts::tests::device(only.peer_id().clone(), grant()),
            _ => panic!("single-device fixture"),
        }
    }

    #[derive(Default)]
    struct MemoryContactRepository {
        contacts: Mutex<Vec<Contact>>,
        fail_replace: Mutex<bool>,
        fail_commit_report: bool,
        fail_reload: bool,
    }

    impl ContactRepository for MemoryContactRepository {
        fn book(&mut self) -> &mut ContactBook {
            panic!("use a disposable profile for account operations")
        }
        fn has_publication(&self) -> Result<bool> {
            Ok(false)
        }
        fn apply(
            &mut self,
            edit: ContactEdit,
        ) -> Result<(Contacts, Option<anyhow::Error>), PersistError> {
            if *self.fail_replace.lock().expect("fail flag lock") {
                return Err(PersistError::Unchanged(
                    anyhow::anyhow!("simulated replace failure\x1b[2J\n")
                        .context("could not save contact decisions"),
                ));
            }
            let mut contacts = self.contacts.lock().unwrap();
            match edit {
                ContactEdit::Add(peer) => contacts.push(Contact::new(peer)),
                ContactEdit::RemoveContact(_) => contacts.clear(),
                _ => panic!("unexpected memory fixture edit"),
            }
            if self.fail_reload {
                return Err(PersistError::Stop(anyhow::anyhow!(
                    "simulated verification failure"
                )));
            }
            Ok((
                independent(&contacts),
                self.fail_commit_report
                    .then(|| anyhow::anyhow!("simulated commit failure")),
            ))
        }
    }

    fn settings_in(directory: &std::path::Path) -> SettingsStore {
        SettingsPaths::new(StorageProfile::DevFile, directory)
            .unwrap()
            .adopt(ProfileLock::acquire(directory).unwrap().into())
            .unwrap()
    }

    fn test_settings() -> SettingsStore {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = settings_in(directory.path());
        settings.keep_directory(directory);
        settings
    }

    fn startup_for_test<R>(
        secret: SecretKey,
        contacts: Contacts,
        repository: R,
    ) -> ChatSessionStartup<R>
    where
        R: ContactRepository + Send + Sync + 'static,
    {
        ChatSessionStartup {
            secret_key: secret,
            contacts,
            repository,
            settings: test_settings(),
            temporary_mode: false,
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
        let mut startup = startup_for_test(secret, Contacts::default(), repository);
        let policy = startup
            .settings
            .settings()
            .with_policy(path_mode, relays)
            .unwrap();
        startup.settings.save(policy).unwrap();
        startup.transport.path_mode = path_mode;
        startup
    }

    struct SessionFixture {
        effects: mpsc::Sender<UiEffect>,
        commands: std::sync::mpsc::Receiver<UiCommand>,
        session: ChatSession,
    }

    async fn started_session_for_test() -> ChatSession {
        let secret = SecretKey::from_bytes(&[61; 32]);
        let (_effect_tx, effect_rx) = mpsc::channel(8);
        let (command_tx, _command_rx) = std::sync::mpsc::channel();
        ChatSession::start(
            startup_for_test(
                secret,
                Contacts::default(),
                MemoryContactRepository::default(),
            ),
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
            startup_for_test(secret, independent(&contacts), repository),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();
        SessionFixture {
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
        connect_pair(SecretKey::generate(), SecretKey::generate(), grant()).await
    }

    async fn connect_pair(
        alice_secret: SecretKey,
        bob_secret: SecretKey,
        bob_grant: Grant,
    ) -> ConnectedPair {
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
            .replace_contacts([(alice_id.clone(), grant())])
            .await
            .unwrap();
        alice_transport
            .replace_contacts([(bob_id.clone(), bob_grant)])
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while alice_client.connection_state(&bob_id, bob_grant).await
            != Some(ContactConnectionState::Connected)
            || bob_client.connection_state(&alice_id, grant()).await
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
            settings_revision: SettingsRevision::default(),
            friend: friend::FriendSession::default(),
            profile: profile::ProfileSession::new(false),
            secret_key: alice_secret,
            transport: alice_transport,
            client: alice_client,
            incoming_rx: alice_incoming,
            connection_events_rx: alice_connection_events,
            effect_rx,
            command_tx,
            contacts: contacts::tests::device(bob_id, bob_grant),
            completions: Default::default(),
            repository,
            settings: test_settings(),
            temporary_mode: false,
            blocked: None,
            fail_bind: false,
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

    pub(super) async fn connect_routes(alice: &ChatTransport, bob: &ChatTransport) {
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

    pub(super) async fn recv_command(commands: &std::sync::mpsc::Receiver<UiCommand>) -> UiCommand {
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
            if !matches!(command, UiCommand::ContactsReplaced(_)) {
                return command;
            }
        }
    }

    #[tokio::test]
    async fn session_shutdown_joins_the_background_transport_owner() {
        let session = started_session_for_test().await;
        session.shutdown().await.unwrap();
    }

    /// Changing the transport mode must rebuild the endpoint and report the
    /// mode the new endpoint was actually bound with.
    #[tokio::test]
    async fn transport_mode_change_rebuilds_and_reports_the_applied_mode() {
        let fixture = session_with_contact().await;

        fixture
            .effects
            .send(initial_mode(IrohPathMode::RelayOnly))
            .await
            .unwrap();

        assert!(matches!(
            recv_non_connection_command(&fixture.commands).await,
            UiCommand::SettingsApplied {
                transport_mode: crate::tui::TransportMode::Saved(IrohPathMode::RelayOnly),
                ..
            }
        ));

        fixture.session.shutdown().await.unwrap();
    }

    /// Requesting the mode that is already applied must not rebuild anything.
    #[tokio::test]
    async fn redundant_transport_mode_request_reports_no_change() {
        let fixture = session_with_contact().await;
        fixture
            .effects
            .send(initial_mode(IrohPathMode::Auto))
            .await
            .unwrap();

        assert!(matches!(
            recv_non_connection_command(&fixture.commands).await,
            UiCommand::SettingsApplied { .. }
        ));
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
        let added = "https://relay.example.test.".to_owned();
        fixture
            .effects
            .send(initial_iroh(IrohEdit::Add(added.clone())))
            .await
            .unwrap();

        let UiCommand::SettingsApplied {
            revision, relays, ..
        } = recv_non_connection_command(&fixture.commands).await
        else {
            panic!("relay rows must be republished")
        };
        let row = relays
            .iter()
            .find(|relay| relay.origin == added)
            .expect("the added relay must be published");
        assert!(row.enabled);
        assert_eq!(row.source, RelaySource::User);

        // Disabling one of several enabled relays must publish it as disabled.
        fixture
            .effects
            .send(UiEffect::EditIroh {
                revision,
                edit: IrohEdit::Enable {
                    index: row.id,
                    enabled: false,
                },
            })
            .await
            .unwrap();
        let mut disabled = None;
        for _ in 0..8 {
            if let UiCommand::SettingsApplied { relays, .. } =
                recv_non_connection_command(&fixture.commands).await
            {
                disabled = Some(relays);
                break;
            }
        }
        let relays = disabled.expect("relay rows must be republished");
        let row = relays
            .iter()
            .find(|relay| relay.origin == added)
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
            .send(initial_iroh(IrohEdit::Remove { index: 1 }))
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::SettingsApplied { relays, .. } => {
                assert_eq!(relays.len(), 1);
                assert_eq!(relays[0].origin, built_in.origin());
                assert_eq!(relays[0].source, RelaySource::BuiltIn);
            }
            other => panic!("expected republished relay rows, got {other:?}"),
        }

        session.shutdown().await.unwrap();
    }

    /// The shipped set must survive a removal request.
    #[tokio::test]
    async fn removing_a_built_in_relay_is_rejected() {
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
            .send(initial_iroh(IrohEdit::Remove { index: 0 }))
            .await
            .unwrap();

        assert!(
            matches!(recv_command(&commands).await, UiCommand::SettingsError(message) if message.contains("built-in"))
        );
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
            .send(initial_iroh(IrohEdit::Enable {
                index: 0,
                enabled: false,
            }))
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::SettingsError(message) => {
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
            .send(initial_iroh(IrohEdit::Enable {
                index: 0,
                enabled: false,
            }))
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::SettingsApplied { relays, .. } => {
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
            .send(initial_mode(IrohPathMode::Auto))
            .await
            .unwrap();

        let command = recv_command(&commands).await;
        match command {
            UiCommand::SettingsError(message) => {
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
        for url in [
            "not a relay",
            "https://name:private@relay.example.test/prefix",
            "https://relay.example.test/?token=private",
            "https://relay.example.test/#private",
            "file:///private",
            "https://relay.example.test/\n",
            "https://use1-1.relay.n0.iroh.link./",
        ] {
            fixture
                .effects
                .send(initial_iroh(IrohEdit::Add(url.into())))
                .await
                .unwrap();
            let UiCommand::SettingsError(message) =
                recv_non_connection_command(&fixture.commands).await
            else {
                panic!("expected URL rejection")
            };
            assert!(message.contains("relays["), "{message}");
            assert!(!message.contains("private"));
        }

        fixture.session.shutdown().await.unwrap();
    }

    #[test]
    fn missing_or_invalid_receipts_do_not_prove_non_delivery() {
        let id = crate::protocol::MessageId::new([1; 16]);
        assert_eq!(
            map_delivery(
                id,
                Ok(DeliveryReceipt {
                    message_id: crate::protocol::MessageId::new([2; 16]),
                    received_at_unix_ms: 1
                })
            ),
            DeliveryState::Unconfirmed
        );
        assert_eq!(
            map_delivery(
                id,
                Err(DeliveryError::Rejected(
                    crate::protocol::RejectionCode::InvalidMessage
                ))
            ),
            DeliveryState::Rejected
        );
        for error in [
            DeliveryError::TimedOut,
            DeliveryError::Transport("stream reset".into()),
            DeliveryError::PathStalled,
            DeliveryError::ProtocolViolation,
            DeliveryError::ShutDown,
            DeliveryError::NotAContact,
        ] {
            assert_eq!(
                map_delivery(id, Err(error.clone())),
                DeliveryState::Unconfirmed,
                "{error}"
            );
        }
        assert_eq!(
            map_delivery(
                id,
                Err(DeliveryError::Rejected(
                    crate::protocol::RejectionCode::UnknownContact
                ))
            ),
            DeliveryState::UnknownContact
        );
        assert_eq!(
            map_delivery(id, Err(DeliveryError::PeerNotConnected)),
            DeliveryState::Failed
        );
    }

    #[tokio::test]
    async fn accepted_send_emits_pending_then_delivered_for_the_same_message() {
        let fixture = connected_sessions().await;
        let session = ChatSession {
            shutdown_tx: fixture.shutdown_tx,
            join: tokio::spawn(fixture.alice.run()),
        };
        fixture
            .effects
            .send(UiEffect::SendText {
                contact_id: grant().contact,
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
        let mut pair = connected_sessions().await;
        let old = pair.alice.transport.endpoint().clone();
        pair.alice
            .transport
            .abort_session_for_test(pair.bob.endpoint().id())
            .await;
        pair.alice
            .handle_effect(initial_mode(IrohPathMode::DirectOnly))
            .await
            .unwrap();
        assert!(old.is_closed());
        assert!(matches!(
            pair.commands.try_recv(),
            Ok(UiCommand::ContactsReplaced(_))
        ));
        assert!(matches!(
            pair.commands.try_recv().unwrap(),
            UiCommand::SettingsApplied {
                transport_mode: crate::tui::TransportMode::Saved(IrohPathMode::DirectOnly),
                ..
            }
        ));
        let UiCommand::SettingsError(message) = pair.commands.try_recv().unwrap() else {
            panic!("expected a transport warning");
        };
        assert!(
            message.contains(IrohPathMode::DirectOnly.display_label()),
            "{message}"
        );
        assert!(message.contains("cleanup failed"), "{message}");
        assert_eq!(
            pair.alice.transport_config.path_mode,
            IrohPathMode::DirectOnly
        );
        assert!(pair.alice.blocked.is_none());
        assert_eq!(
            visible_settings(&pair.alice.settings).mode(),
            IrohPathMode::DirectOnly
        );
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn mode_switch_preserves_acknowledged_incoming_text_waiting_for_the_ui() {
        let mut pair = connected_sessions().await;
        let peer = pair.alice.contacts.peer(grant()).unwrap().clone();
        pair.alice
            .contacts
            .settle(&peer, grant(), DeliveryState::UnknownContact);
        let mut expected = pair.alice.contacts.clone();
        expected.reset_connections();
        let alice_id = peer_id_from_secret(&pair.alice.secret_key);
        let receipt = pair
            .bob_client
            .send_text(alice_id, grant(), "before swap")
            .await
            .unwrap()
            .wait()
            .await
            .unwrap();
        pair.alice
            .handle_effect(initial_mode(IrohPathMode::DirectOnly))
            .await
            .unwrap();
        let commands = pair.commands.try_iter().collect::<Vec<_>>();
        assert!(commands.iter().any(|command| matches!(
            command,
            UiCommand::SettingsApplied {
                transport_mode: crate::tui::TransportMode::Saved(IrohPathMode::DirectOnly),
                ..
            }
        )));
        assert!(commands.iter().any(|command|matches!(command,UiCommand::ContactsReplaced(rows) if rows[0].devices[0].connection_state==ContactConnectionState::Connecting)));
        assert!(!commands.iter().any(|command|matches!(command,UiCommand::ContactsReplaced(rows) if rows[0].devices[0].connection_state.is_connected())));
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
        assert_eq!(pair.alice.contacts, expected);
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn send_to_removed_contact_persists_first_then_keeps_draft_via_send_rejected() {
        let fixture = session_with_contact().await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            match recv_command(&fixture.commands).await {
                UiCommand::ContactsReplaced(rows)
                    if rows[0].connection_state() == ContactConnectionState::NotConnected =>
                {
                    break;
                }
                UiCommand::ContactsReplaced(_) => {}
                other => panic!("unexpected command while waiting for dial settle: {other:?}"),
            }
            assert!(tokio::time::Instant::now() < deadline);
        }
        fixture
            .effects
            .send(UiEffect::RemoveContact(grant().contact))
            .await
            .unwrap();
        assert!(matches!(
            recv_command(&fixture.commands).await,
            UiCommand::ContactsReplaced(rows) if rows.is_empty()
        ));
        fixture
            .effects
            .send(UiEffect::SendText {
                contact_id: grant().contact,
                body: "hello".into(),
            })
            .await
            .unwrap();
        assert_eq!(
            recv_non_connection_command(&fixture.commands).await,
            UiCommand::SendRejected {
                contact_id: grant().contact,
                message: "Contact is not available".to_owned(),
            }
        );
        assert!(matches!(
            fixture.commands.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty) | Ok(UiCommand::ContactsReplaced(_))
        ));
        fixture.session.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn independent_removal_rechecks_the_live_grant_after_confirmation() {
        let mut pair = connected_sessions().await;
        let peer = pair.alice.contacts.peer(grant()).unwrap().clone();
        while let Ok(event) = pair.alice.connection_events_rx.try_recv() {
            pair.alice.contacts.observe(event);
        }
        assert_eq!(
            pair.alice.contacts.views()[0].connection_state(),
            ContactConnectionState::Connected
        );
        pair.alice.transport.replace_contacts([]).await.unwrap();
        pair.bob.shutdown().await.unwrap();
        pair.alice
            .transport
            .replace_contacts(pair.alice.contacts.peers())
            .await
            .unwrap();
        assert_eq!(
            pair.alice.client.connection_state(&peer, grant()).await,
            Some(ContactConnectionState::Connecting)
        );
        pair.alice
            .handle_effect(UiEffect::RemoveContact(grant().contact))
            .await
            .unwrap();
        assert!(
            matches!(pair.commands.try_recv(),Ok(UiCommand::ShowStatus(message)) if message.contains("while connecting"))
        );
        assert_eq!(pair.alice.repository.contacts.lock().unwrap().len(), 1);
        assert_eq!(pair.alice.contacts.owner(&peer), Some(grant()));
        pair.alice.transport.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn uncertain_contact_edits_follow_verified_permissions() {
        let mut pair = connected_sessions().await;
        let peer = pair.alice.contacts.peer(grant()).unwrap().clone();
        *pair.alice.repository.fail_replace.lock().unwrap() = true;
        let before = pair.alice.contacts.clone();
        pair.alice
            .handle_effect(UiEffect::RemoveContact(grant().contact))
            .await
            .unwrap();
        assert_eq!(pair.alice.contacts, before);
        assert!(
            matches!(pair.commands.try_recv(),Ok(UiCommand::ShowStatus(message))
                if message.contains("could not save contact decisions: simulated replace failure")
                    && !message.chars().any(char::is_control))
        );
        assert_eq!(
            pair.alice.client.connection_state(&peer, grant()).await,
            Some(ContactConnectionState::Connected)
        );
        *pair.alice.repository.fail_replace.lock().unwrap() = false;
        pair.alice.repository.fail_commit_report = true;
        pair.alice
            .handle_effect(UiEffect::RemoveContact(grant().contact))
            .await
            .unwrap();
        assert_eq!(
            pair.commands.try_recv().unwrap(),
            UiCommand::ContactsReplaced(vec![])
        );
        assert!(
            matches!(pair.commands.try_recv(),Ok(UiCommand::ShowStatus(message)) if message.contains("simulated commit failure"))
        );
        assert!(pair.alice.repository.contacts.lock().unwrap().is_empty());
        assert_eq!(pair.alice.contacts.len(), 0);
        assert_eq!(
            pair.alice.client.connection_state(&peer, grant()).await,
            None
        );
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn unverifiable_removal_stops_the_live_session() {
        let mut pair = connected_sessions().await;
        pair.alice.repository.fail_commit_report = true;
        pair.alice.repository.fail_reload = true;
        pair.effects
            .send(UiEffect::RemoveContact(grant().contact))
            .await
            .unwrap();
        let error = tokio::time::timeout(Duration::from_secs(5), pair.alice.run())
            .await
            .expect("session did not stop")
            .unwrap_err();
        assert!(format!("{error:#}").contains("simulated verification failure"));
        assert!(pair.effects.is_closed());
        pair.bob.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn whole_contact_cleanup_failure_retires_connected_and_dialing_grants() {
        use crate::{invitation::test_roster, storage::account};
        let directory = tempfile::tempdir().unwrap();
        let lock = ProfileLock::acquire(directory.path()).unwrap();
        let (identity, mut db) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
        let alice = crate::network::identity::restore_secret(identity.device.as_ref()).unwrap();
        let bob = SecretKey::generate();
        let second = SecretKey::generate();
        let unrelated = peer_id_from_secret(&SecretKey::generate());
        let primary = peer_id_from_secret(&bob);
        let secondary = peer_id_from_secret(&second);
        let now = nostr::types::Timestamp::now().as_secs();
        let author = nostr::key::Keys::generate();
        db.accept(
            test_roster(&author, &[&bob, &second], &[], now - 1),
            |_, _| Ok(()),
        )
        .unwrap();
        let initial = db.load().unwrap();
        let snapshot = db
            .apply(&initial, ContactEdit::Add(unrelated.clone()))
            .unwrap();
        let retained = snapshot.owner(&unrelated).unwrap();
        let id = snapshot.owner(&primary).unwrap().contact;
        let principal = snapshot.owner(&primary).unwrap();
        let other = snapshot.owner(&secondary).unwrap();
        let mut contacts = Contacts::from_snapshot(&snapshot);
        let mut book = ContactBook::new(StorageProfile::DevFile, lock.into(), snapshot);
        let pair = connect_pair(alice, bob.clone(), principal).await;
        let transport = &pair.alice.transport;
        transport.replace_contacts(contacts.peers()).await.unwrap();
        assert_eq!(
            pair.alice
                .client
                .connection_state(&primary, principal)
                .await,
            Some(ContactConnectionState::Connected)
        );
        assert!(matches!(
            pair.alice.client.connection_state(&secondary, other).await,
            Some(ContactConnectionState::Connecting | ContactConnectionState::NotConnected)
        ));
        transport
            .abort_session_for_test(pair.bob.endpoint().id())
            .await;
        let applied = replace_contacts(transport, &mut book, &mut contacts, |book| {
            book.apply(ContactEdit::RemoveContact(id))
        })
        .await
        .unwrap();
        assert!(matches!(
            applied.transport,
            AppliedTransport::PreviousShutdownFailed(_)
        ));
        for (peer, binding) in [(&primary, principal), (&secondary, other)] {
            assert_eq!(
                pair.alice.client.connection_state(peer, binding).await,
                None
            );
            assert!(matches!(
                pair.alice
                    .client
                    .send_text(peer.clone(), binding, "denied")
                    .await,
                Err(DeliveryError::NotAContact)
            ));
        }
        assert_eq!(contacts.peers(), vec![(unrelated.clone(), retained)]);
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
        drop(book);
        drop(db);
        let lock = ProfileLock::acquire(directory.path()).unwrap();
        let mut db = account::reopen(&lock).unwrap();
        let reopened = db.load().unwrap();
        assert_eq!(reopened.owner(&unrelated), Some(retained));
        assert_eq!(Contacts::from_snapshot(&reopened), contacts);
        assert!(reopened.contact(id).is_some());
        db.accept(
            test_roster(&author, &[&bob, &second], &[], now),
            |_, restored| {
                assert_eq!(restored, &[primary.clone(), secondary.clone()]);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(db.load().unwrap().owner(&secondary).unwrap().contact, id);
    }

    #[tokio::test]
    async fn signed_grant_can_be_removed_during_dial_and_stays_removed_on_reload() {
        use crate::{invitation::test_roster, storage::account};
        let directory = tempfile::tempdir().unwrap();
        let lock = ProfileLock::acquire(directory.path()).unwrap();
        let (identity, mut database) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
        let secret = crate::network::identity::restore_secret(identity.device.as_ref()).unwrap();
        let primary = SecretKey::generate();
        let primary_id = peer_id_from_secret(&primary);
        let device = SecretKey::generate();
        let peer = peer_id_from_secret(&device);
        database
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
        let snapshot = database.load().unwrap();
        let retired = snapshot.owner(&peer).unwrap();
        let mut startup = startup_for_test(
            secret,
            Contacts::from_snapshot(&snapshot),
            ContactBook::new(StorageProfile::DevFile, lock.into(), snapshot),
        );
        startup.transport.dial_timeout = Duration::from_secs(5);
        let (effects, rx) = mpsc::channel(8);
        let (tx, commands) = std::sync::mpsc::channel();
        let session = ChatSession::start(startup, rx, tx).await.unwrap();
        let UiCommand::ContactsReplaced(rows) = recv_command(&commands).await else {
            panic!("missing status")
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].devices.len(), 2);
        effects.send(UiEffect::RemoveDevice(retired)).await.unwrap();
        loop {
            let UiCommand::ContactsReplaced(rows) = recv_command(&commands).await else {
                panic!("missing committed devices")
            };
            if rows[0].devices.len() == 1 {
                assert_eq!(rows[0].devices[0].peer_id, primary_id);
                break;
            }
        }
        for effect in [
            UiEffect::RemoveDevice(retired),
            UiEffect::RetryContact(retired),
        ] {
            effects.send(effect).await.unwrap();
            assert!(
                matches!(recv_non_connection_command(&commands).await,UiCommand::ShowStatus(message) if message.contains("permission changed"))
            );
        }
        effects
            .send(UiEffect::SendText {
                contact_id: retired.contact,
                body: "denied".into(),
            })
            .await
            .unwrap();
        assert!(
            matches!(recv_non_connection_command(&commands).await,UiCommand::SendRejected{contact_id,..} if contact_id==retired.contact)
        );
        let remaining = database.load().unwrap();
        assert!(remaining.grants().map(|(peer, _)| peer).eq([&primary_id]));
        // Simulate a durable withdrawal that the runtime has not observed.
        // A stale edit cannot claim another transaction's decision.
        database
            .apply(
                &remaining,
                ContactEdit::Remove(remaining.owner(&primary_id).unwrap().id),
            )
            .unwrap();
        drop(database);
        effects
            .send(UiEffect::RemoveContact(retired.contact))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), effects.closed())
            .await
            .unwrap();
        let failure = session.shutdown().await.unwrap_err();
        assert!(failure.to_string().contains("Unexpected permissions"));
        let lock = ProfileLock::acquire(directory.path()).unwrap();
        let reloaded = account::reopen(&lock).unwrap().load().unwrap();
        assert!(reloaded.grants().next().is_none());
        assert_eq!(
            reloaded.approvals[0].event(),
            remaining.approvals[0].event()
        );
    }

    #[tokio::test]
    async fn removed_contact_stays_revoked_after_session_cleanup_failure() {
        let mut pair = connected_sessions().await;
        let peer = pair.alice.contacts.peer(grant()).unwrap().clone();
        pair.alice
            .transport
            .abort_session_for_test(pair.bob.endpoint().id())
            .await;
        pair.alice
            .handle_effect(UiEffect::RemoveContact(grant().contact))
            .await
            .unwrap();
        assert!(pair.alice.repository.contacts.lock().unwrap().is_empty());
        assert_eq!(pair.alice.contacts.len(), 0);
        assert_eq!(
            pair.commands.try_recv().unwrap(),
            UiCommand::ContactsReplaced(vec![])
        );
        assert!(
            matches!(pair.commands.try_recv(), Ok(UiCommand::ShowStatus(message)) if message.contains("cleanup failed"))
        );
        pair.alice
            .rebuild_transport(IrohPathMode::Auto)
            .await
            .unwrap();
        assert_eq!(
            pair.alice.client.connection_state(&peer, grant()).await,
            None
        );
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
            startup_for_test(secret, Contacts::default(), repository),
            effect_rx,
            command_tx,
        )
        .await
        .unwrap();
        effects
            .send(UiEffect::PersistContact(peer.clone()))
            .await
            .unwrap();
        assert!(
            matches!(recv_command(&commands).await,UiCommand::ContactsReplaced(rows) if rows[0].devices[0].peer_id==peer)
        );
        assert_eq!(
            recv_non_connection_command(&commands).await,
            UiCommand::ContactAdded(grant().contact)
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
            startup_for_test(secret, Contacts::default(), repository),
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
                assert!(
                    message.contains("could not save contact decisions: simulated replace failure")
                );
                assert!(!message.chars().any(char::is_control));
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
            startup_for_test(
                secret,
                contacts::tests::device(peer.clone(), grant()),
                repository,
            ),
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
            UiCommand::ContactAlreadyExists(grant().contact)
        );
        session.shutdown().await.unwrap();
    }
}
