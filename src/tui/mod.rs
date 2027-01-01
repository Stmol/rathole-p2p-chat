//! Terminal UI lifecycle, event loop, and component composition.
//!
//! The TUI owns presentation state and terminal resources. It sends `UiEffect`
//! values to the application session and applies incoming `UiCommand` values
//! through `TuiApp`; network and storage work never runs inside a renderer.

mod action;
mod app;
mod components;
mod config;
mod input;
mod layout;
mod model;
mod session;
mod theme;
mod ui;

use std::{
    io,
    time::{Duration, Instant},
};

use crate::logging::{self, LogFields};
use anyhow::Result;
use crossterm::event;
use ratatui::{Terminal, backend::CrosstermBackend};
use tokio::sync::mpsc::error::TrySendError;

pub(crate) use app::{TuiApp, UiCommand, UiEffect};
pub(crate) use model::{ContactView, DeliveryState, DeviceView, RelayView, TransportMode, TuiData};

/// Runs the terminal UI until the application requests quit.
///
/// An unnamed profile always gets offline setup, including after CLI creation.
///
/// # Errors
/// Reports setup, event loop and restoration failures together.
pub(crate) fn run(
    data: TuiData,
    effect_tx: tokio::sync::mpsc::Sender<UiEffect>,
    command_rx: std::sync::mpsc::Receiver<UiCommand>,
    created: bool,
) -> Result<()> {
    session::run(|| {
        let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        run_loop(&mut terminal, data, effect_tx, command_rx, created)
    })
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    data: TuiData,
    effect_tx: tokio::sync::mpsc::Sender<UiEffect>,
    command_rx: std::sync::mpsc::Receiver<UiCommand>,
    created: bool,
) -> Result<()> {
    // Brief startup frame before accepting input.
    terminal.draw(|frame| {
        use ratatui::{
            style::Style,
            widgets::{Block, Paragraph},
        };
        frame.render_widget(Block::new().style(Style::default()), frame.area());
        frame.render_widget(Paragraph::new("Opening chat…").centered(), frame.area());
    })?;

    let mut app = TuiApp::new(data, config::UiConfig::default());
    app.offer_setup(created);

    let blink_interval = Duration::from_millis(500);
    let mut next_blink = Instant::now() + blink_interval;
    let connecting_frame_interval = Duration::from_millis(125);
    let mut next_connecting_frame = Instant::now() + connecting_frame_interval;

    while !app.should_quit {
        drain_commands(&mut app, &command_rx, &effect_tx);
        // A fatal session error must leave the alternate screen before
        // session.shutdown().await reports the recovery instructions.
        if effect_tx.is_closed() {
            break;
        }
        let now = Instant::now();
        if now >= next_connecting_frame {
            app.advance_connecting_animation();
            next_connecting_frame = now + connecting_frame_interval;
        }
        let mut rendered = ui::RenderedFrame::Resize;
        terminal.draw(|frame| rendered = ui::render(frame, &app))?;
        let input = rendered.input_context(&mut app);
        let timeout = next_blink
            .saturating_duration_since(Instant::now())
            .min(next_connecting_frame.saturating_duration_since(Instant::now()))
            .min(Duration::from_millis(50));
        if event::poll(timeout)? {
            let action = input::action_for_event(input, event::read()?);
            if action != action::Action::Noop {
                app.update(action);
                dispatch_effect(&mut app, &effect_tx);
                drain_commands(&mut app, &command_rx, &effect_tx);
                next_blink = Instant::now() + blink_interval;
            }
        } else if Instant::now() >= next_blink {
            app.toggle_cursor_blink();
            next_blink = Instant::now() + blink_interval;
        }
    }
    Ok(())
}

/// Maximum number of queued application commands applied in one frame.
const COMMAND_DRAIN_LIMIT: usize = 64;

/// Invalidated reviews must release the session without waiting for another key.
fn drain_commands(
    app: &mut TuiApp,
    command_rx: &std::sync::mpsc::Receiver<UiCommand>,
    effect_tx: &tokio::sync::mpsc::Sender<UiEffect>,
) {
    for _ in 0..COMMAND_DRAIN_LIMIT {
        match command_rx.try_recv() {
            Ok(command) => {
                app.apply_command(command);
                dispatch_effect(app, effect_tx);
            }
            Err(std::sync::mpsc::TryRecvError::Empty)
            | Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
        }
    }
}

fn dispatch_effect(app: &mut TuiApp, effect_tx: &tokio::sync::mpsc::Sender<UiEffect>) {
    let Some(effect) = app.take_effect() else {
        return;
    };
    let (event, fields) = match &effect {
        UiEffect::Friend(_) => ("ui_effect_friend_dispatched", LogFields::default()),
        UiEffect::Profile(_) => ("ui_effect_profile_dispatched", LogFields::default()),
        UiEffect::RemoveContact(id) => ("ui_effect_remove_contact_dispatched", contact_log(*id)),
        UiEffect::RemoveDevice(grant) => (
            "ui_effect_remove_device_dispatched",
            contact_log(grant.contact).detail("grant_id", grant.id.get().to_string()),
        ),
        UiEffect::RetryContact(grant) => (
            "ui_effect_retry_contact_dispatched",
            contact_log(grant.contact).detail("grant_id", grant.id.get().to_string()),
        ),
        UiEffect::SetTransportMode { mode, .. } => (
            "ui_effect_set_transport_mode_dispatched",
            LogFields::default().detail("path_mode", mode.as_str()),
        ),
        UiEffect::EditIroh { .. } => ("ui_effect_edit_iroh_dispatched", LogFields::default()),
        UiEffect::EditNostr { .. } => ("ui_effect_edit_nostr_dispatched", LogFields::default()),
        UiEffect::SendText { contact_id, body } => (
            "ui_effect_send_text_dispatched",
            contact_log(*contact_id).body_bytes(body.len()),
        ),
    };
    // The TUI is the sole sender. A local review can lead to a session
    // preview, then a confirmation or cancellation. Keep room for both,
    // independently of the friend cancellation slot held from the first
    // preview request until dismissal, completion or commitment.
    use crate::domain::account_profile::ProfileIntent;
    let reserved = usize::from(app.friend_needs_cancel())
        + match &effect {
            UiEffect::Profile(ProfileIntent::HoldReview) => 2,
            UiEffect::Profile(
                ProfileIntent::ReviewShare(..)
                | ProfileIntent::ReviewRefresh(..)
                | ProfileIntent::ReviewPublication(..),
            ) => 1,
            _ => 0,
        };
    let sent = if effect_tx.capacity() <= reserved && !effect_tx.is_closed() {
        Err(TrySendError::Full(effect))
    } else {
        effect_tx.try_send(effect)
    };
    let Err(error) = sent else {
        logging::log_event("tui", event, fields);
        return;
    };
    let full = matches!(error, TrySendError::Full(_));
    logging::log_warn(
        "tui",
        "ui_effect_dropped",
        fields.reason(if full { "full" } else { "closed" }),
    );
    let effect = error.into_inner();
    // A continuation can race with chat queued while a search was hidden.
    // Release the live session using the reserved slot before closing its UI.
    use crate::domain::friend::FriendIntent;
    if full
        && let UiEffect::Friend(
            FriendIntent::SearchNames(id, _)
            | FriendIntent::SelectCandidate(id, _)
            | FriendIntent::Search(id, _),
        ) = &effect
    {
        match effect_tx.try_send(UiEffect::Friend(FriendIntent::Cancel(*id))) {
            Ok(()) => {}
            Err(TrySendError::Closed(_)) => {
                app.apply_command(queue_failure(effect, false));
                return;
            }
            Err(TrySendError::Full(_)) => unreachable!("missing friend cancellation slot"),
        }
    }
    app.apply_command(queue_failure(effect, full));
}

/// Profile failures accept only static messages. Keep every queue rejection
/// independent of the submitted text or the underlying transport.
fn queue_failure(effect: UiEffect, full: bool) -> UiCommand {
    use crate::domain::{
        account_profile::{ProfileIntent, ProfileUpdate},
        friend::{FriendIntent, FriendUpdate},
    };
    macro_rules! failure {
        ($operation:literal) => {
            if full {
                concat!($operation, " failed: busy, retry")
            } else {
                concat!($operation, " failed: channel closed")
            }
        };
    }
    match effect {
        UiEffect::SetTransportMode { .. } => {
            UiCommand::SettingsError(failure!("Mode change").into())
        }
        UiEffect::EditNostr { .. } => UiCommand::SettingsError(failure!("Nostr edit").into()),
        UiEffect::EditIroh { .. } => UiCommand::SettingsError(failure!("Iroh edit").into()),
        UiEffect::Friend(intent) => {
            let message = match intent {
                FriendIntent::Preview(..) => failure!("Preview"),
                FriendIntent::SearchNames(..) => failure!("Name search"),
                FriendIntent::SelectCandidate(..) => failure!("Account selection"),
                FriendIntent::Refresh(..) => failure!("Refresh"),
                FriendIntent::RefreshName(..) => failure!("Name check"),
                FriendIntent::Recheck(..) => failure!("Recheck"),
                FriendIntent::Search(..) => failure!("Search"),
                FriendIntent::Confirm(..) => failure!("Approval"),
                FriendIntent::Cancel(..) => {
                    return UiCommand::ShowStatus(failure!("Cancel search").into());
                }
                FriendIntent::Rename(..) => failure!("Rename"),
                FriendIntent::Copy(..) => failure!("Copy npub"),
            };
            UiCommand::Friend(FriendUpdate::Failed(intent.id(), message.into(), vec![]))
        }
        UiEffect::Profile(intent) => {
            let message = match intent {
                ProfileIntent::Save(..) => failure!("Save name"),
                ProfileIntent::Copy(..) => failure!("Copy npub"),
                ProfileIntent::ReviewShare(..) => failure!("Share review"),
                ProfileIntent::ConfirmShare(..) => failure!("Copy nprofile"),
                ProfileIntent::ReviewPublication(..) => failure!("Publish review"),
                ProfileIntent::ConfirmPublication(..) => failure!("Publish"),
                ProfileIntent::Stop(..) => failure!("Stop"),
                ProfileIntent::ReviewRefresh(..) => failure!("Daily check review"),
                ProfileIntent::ConfirmRefresh(..) => failure!("Save daily checks"),
                ProfileIntent::StopRefresh(..) => failure!("Stop daily checks"),
                ProfileIntent::HoldReview => {
                    return UiCommand::Profile(ProfileUpdate::ReviewUnavailable(failure!(
                        "Review"
                    )));
                }
                ProfileIntent::Cancel => {
                    return UiCommand::ShowStatus(failure!("Cancel review").into());
                }
            };
            UiCommand::Profile(ProfileUpdate::Failed(
                intent.request_id().expect("profile request"),
                message,
            ))
        }
        UiEffect::SendText { contact_id, .. } => UiCommand::SendRejected {
            contact_id,
            message: failure!("Send").into(),
        },
        UiEffect::RemoveContact(id) => {
            UiCommand::ContactStatus(id, failure!("Remove contact").into())
        }
        UiEffect::RemoveDevice(grant) => {
            UiCommand::ContactStatus(grant.contact, failure!("Remove device").into())
        }
        UiEffect::RetryContact(grant) => {
            UiCommand::ContactStatus(grant.contact, failure!("Reconnect").into())
        }
    }
}

fn contact_log(id: crate::domain::contact::ContactId) -> LogFields {
    LogFields::default().detail("contact_id", id.get().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{domain::connection::ContactConnectionState, tui::action::Action};
    pub(super) const ENDPOINT: &str =
        "890456a6bd1534a61bc194d54987895b3547f91d3293abca294ce944f06cec88";
    pub(super) fn account_id() -> crate::domain::identity::AccountId {
        crate::domain::identity::AccountId::parse_npub(
            "npub1uy8jwk0rr09dmnx3p5fnx7ggkq0ks59kh83j0nl4zlgzkq7uz8fs08laer",
        )
        .expect("valid demo account")
    }

    pub(super) fn other_account() -> crate::domain::identity::AccountId {
        crate::domain::identity::AccountId::from_public_key(
            nostr::key::PublicKey::from_hex(
                "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d",
            )
            .unwrap(),
        )
        .unwrap()
    }

    pub(super) fn profile() -> crate::domain::account_profile::ProfileView {
        use crate::domain::account_profile::{ProfileRole, ProfileView};
        ProfileView {
            account: account_id(),
            name: None,
            role: ProfileRole::Primary,
            hints: vec![],
            targets: vec![],
            sources: vec![],
            refresh_relays: vec![],
            refresh_pause: None,
            publication: None,
            metadata: None,
            publication_pause: None,
            failed_stops: Default::default(),
        }
    }

    pub(super) fn verified_contact(index: u8) -> ContactView {
        let mut row = contact(index);
        row.devices[0].role = Some(crate::domain::account_profile::ProfileRole::Primary);
        ContactView::new(row.id(), None, Some(account_id()), row.devices, false)
    }
    pub(super) fn contact(index: u8) -> ContactView {
        use crate::domain::{
            connection::{ContactRecovery, SelectedPath},
            contact::{ContactId, Grant, GrantId},
        };
        let id = ContactId::new(index.into()).unwrap();
        ContactView::new(
            id,
            None,
            None,
            vec![DeviceView {
                grant: Grant {
                    contact: id,
                    id: GrantId::new(index.into()).unwrap(),
                },
                role: None,
                connection_state: ContactConnectionState::NotConnected,
                selected_path: SelectedPath::unknown(),
                connected_since: None,
                recovery: ContactRecovery::idle(),
            }],
            false,
        )
    }

    fn submitting_app() -> TuiApp {
        let mut app = TuiApp::demo();
        let mut contact = contact(2);
        contact.devices[0].connection_state = ContactConnectionState::Connected;
        app.apply_command(UiCommand::ContactsReplaced(vec![contact]));
        app.update(Action::EnterInsert);
        app.update(Action::Paste("draft".into()));
        app.update(Action::SubmitDraft);
        app
    }

    #[test]
    fn full_effect_channel_allows_one_manual_retry_after_capacity_returns() {
        let mut app = submitting_app();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        tx.try_send(UiEffect::RetryContact(contact(2).devices[0].grant))
            .unwrap();
        dispatch_effect(&mut app, &tx);
        assert_eq!(app.chat_props().draft, "draft");
        assert_eq!(app.status(), Some("Send failed: busy, retry"));
        assert!(matches!(rx.try_recv(), Ok(UiEffect::RetryContact(_))));
        app.update(Action::SubmitDraft);
        dispatch_effect(&mut app, &tx);
        assert!(matches!(rx.try_recv(), Ok(UiEffect::SendText {body, ..}) if body == "draft"));
        app.update(Action::SubmitDraft);
        dispatch_effect(&mut app, &tx);
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
    }

    #[test]
    fn closed_effect_channel_reports_shutdown_and_keeps_unsent_text() {
        let mut app = submitting_app();
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        drop(rx);
        dispatch_effect(&mut app, &tx);
        assert_eq!(app.chat_props().draft, "draft");
        assert_eq!(app.status(), Some("Send failed: channel closed"));
        app.update(Action::SubmitDraft);
        assert!(
            matches!(app.take_effect(), Some(UiEffect::SendText {body, ..}) if body == "draft")
        );
    }

    #[test]
    fn drain_commands_applies_every_pending_command_before_the_next_frame() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (effects, _receiver) = tokio::sync::mpsc::channel(1);
        let mut app = TuiApp::demo();
        tx.send(UiCommand::ShowStatus("first".into())).unwrap();
        tx.send(UiCommand::ShowStatus("second".into())).unwrap();
        drain_commands(&mut app, &rx, &effects);
        assert_eq!(app.status(), Some("second"));
    }

    #[test]
    fn drain_commands_caps_work_per_tick_and_leaves_the_remainder() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (effects, _receiver) = tokio::sync::mpsc::channel(1);
        let mut app = TuiApp::demo();
        for index in 1..=65 {
            tx.send(UiCommand::ShowStatus(format!("status-{index}")))
                .unwrap();
        }
        drain_commands(&mut app, &rx, &effects);
        assert_eq!(app.status(), Some("status-64"));
        drain_commands(&mut app, &rx, &effects);
        assert_eq!(app.status(), Some("status-65"));
    }
}
