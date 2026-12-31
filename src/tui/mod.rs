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
use crossterm::event::{self, Event, KeyEventKind};
use ratatui::{Terminal, backend::CrosstermBackend};
use tokio::sync::mpsc::error::TrySendError;

pub(crate) use app::{TuiApp, UiCommand, UiEffect};
pub(crate) use model::{ContactView, DeliveryState, RelayView, TuiData};

/// Runs the terminal UI until the application requests quit.
///
/// `created` selects the first-run identity
/// modal; the session bridge remains responsible for interpreting effects.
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
    if created {
        app.show_identity();
    }

    let blink_interval = Duration::from_millis(500);
    let mut next_blink = Instant::now() + blink_interval;
    let connecting_frame_interval = Duration::from_millis(125);
    let mut next_connecting_frame = Instant::now() + connecting_frame_interval;

    while !app.should_quit {
        drain_commands(&mut app, &command_rx);
        let now = Instant::now();
        if now >= next_connecting_frame {
            app.advance_connecting_animation();
            next_connecting_frame = now + connecting_frame_interval;
        }
        let mut details_scroll = None;
        terminal.draw(|frame| details_scroll = ui::render(frame, &app))?;
        if let Some(offset) = details_scroll {
            app.set_details_scroll(offset);
        }
        let timeout = next_blink
            .saturating_duration_since(Instant::now())
            .min(next_connecting_frame.saturating_duration_since(Instant::now()))
            .min(Duration::from_millis(50));
        if event::poll(timeout)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    let action = input::action_for_key(app.input_context(), key);
                    app.update(action);
                    dispatch_effect(&mut app, &effect_tx);
                    drain_commands(&mut app, &command_rx);
                    next_blink = Instant::now() + blink_interval;
                }
                Event::Paste(text) => {
                    app.update(action::Action::Paste(text));
                    dispatch_effect(&mut app, &effect_tx);
                    drain_commands(&mut app, &command_rx);
                    next_blink = Instant::now() + blink_interval;
                }
                Event::Resize(_, _) => {}
                _ => {}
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

/// Applies a bounded batch of incoming commands before the next render.
fn drain_commands(app: &mut TuiApp, command_rx: &std::sync::mpsc::Receiver<UiCommand>) {
    for _ in 0..COMMAND_DRAIN_LIMIT {
        match command_rx.try_recv() {
            Ok(command) => app.apply_command(command),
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
        UiEffect::PersistContact(peer_id) => (
            "ui_effect_persist_contact_dispatched",
            LogFields::default().peer(peer_id),
        ),
        UiEffect::RemoveContact(peer_id) => (
            "ui_effect_remove_contact_dispatched",
            LogFields::default().peer(peer_id),
        ),
        UiEffect::RetryContact(peer_id) => (
            "ui_effect_retry_contact_dispatched",
            LogFields::default().peer(peer_id),
        ),
        UiEffect::SetTransportMode(mode) => (
            "ui_effect_set_transport_mode_dispatched",
            LogFields::default().detail("path_mode", mode.as_str()),
        ),
        UiEffect::SetRelayEnabled { enabled, .. } => (
            "ui_effect_set_relay_enabled_dispatched",
            LogFields::default().detail("enabled", enabled.to_string()),
        ),
        UiEffect::AddRelay { .. } => ("ui_effect_add_relay_dispatched", LogFields::default()),
        UiEffect::RemoveRelay { .. } => ("ui_effect_remove_relay_dispatched", LogFields::default()),
        UiEffect::CopyText(text) => (
            "ui_effect_copy_text_dispatched",
            LogFields::default().detail("text_bytes", text.len().to_string()),
        ),
        UiEffect::SendText { peer_id, body } => (
            "ui_effect_send_text_dispatched",
            LogFields::default().peer(peer_id).body_bytes(body.len()),
        ),
    };
    let (effect, reason, message) = match effect_tx.try_send(effect) {
        Ok(()) => {
            logging::log_event("tui", event, fields);
            return;
        }
        Err(TrySendError::Full(effect)) => (effect, "full", "Application is busy. Try again"),
        Err(TrySendError::Closed(effect)) => (effect, "closed", "Application channel closed"),
    };
    logging::log_warn("tui", "ui_effect_dropped", fields.reason(reason));
    app.apply_command(match effect {
        UiEffect::SendText { peer_id, .. } => UiCommand::SendRejected {
            peer_id,
            message: message.to_owned(),
        },
        _ => UiCommand::ShowStatus(message.to_owned()),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::connection::ContactConnectionState, network::identity::peer_id_from_secret,
        tui::action::Action,
    };

    pub(super) fn account_id() -> crate::domain::identity::AccountId {
        crate::domain::identity::AccountId::parse_npub(
            "npub1uy8jwk0rr09dmnx3p5fnx7ggkq0ks59kh83j0nl4zlgzkq7uz8fs08laer",
        )
        .expect("valid demo account")
    }

    fn submitting_app() -> TuiApp {
        let mut app = TuiApp::demo();
        let mut contact =
            ContactView::from_peer_id(peer_id_from_secret(&iroh::SecretKey::from_bytes(&[2; 32])));
        contact.connection_state = ContactConnectionState::Connected;
        app.apply_command(UiCommand::ContactAdded(contact));
        app.update(Action::EnterInsert);
        app.update(Action::Paste("draft".into()));
        app.update(Action::SubmitDraft);
        app
    }

    #[test]
    fn full_effect_channel_allows_one_manual_retry_after_capacity_returns() {
        let mut app = submitting_app();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        tx.try_send(UiEffect::CopyText("busy".into())).unwrap();
        dispatch_effect(&mut app, &tx);
        assert_eq!(app.chat_props().draft, "draft");
        assert!(app.status().unwrap().contains("busy"));
        assert!(matches!(rx.try_recv(), Ok(UiEffect::CopyText(_))));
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
        assert!(app.status().unwrap().contains("closed"));
        app.update(Action::SubmitDraft);
        assert!(
            matches!(app.take_effect(), Some(UiEffect::SendText {body, ..}) if body == "draft")
        );
    }

    #[test]
    fn drain_commands_applies_every_pending_command_before_the_next_frame() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = TuiApp::demo();
        tx.send(UiCommand::ShowStatus("first".into())).unwrap();
        tx.send(UiCommand::ShowStatus("second".into())).unwrap();
        drain_commands(&mut app, &rx);
        assert_eq!(app.status(), Some("second"));
    }

    #[test]
    fn drain_commands_caps_work_per_tick_and_leaves_the_remainder() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = TuiApp::demo();
        for index in 1..=65 {
            tx.send(UiCommand::ShowStatus(format!("status-{index}")))
                .unwrap();
        }
        drain_commands(&mut app, &rx);
        assert_eq!(app.status(), Some("status-64"));
        drain_commands(&mut app, &rx);
        assert_eq!(app.status(), Some("status-65"));
    }
}
