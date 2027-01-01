//! Top-level frame composition for the typed TUI components.
//!
//! This module calculates the layout once, builds immutable component props at
//! the application boundary, and delegates each visible region to its renderer.

use ratatui::{
    Frame,
    style::Style,
    widgets::{Block, Paragraph},
};

use super::{
    app::TuiApp,
    components::{
        overlay::render_settings_error, render_chat, render_details, render_footer, render_overlay,
        render_sidebar,
    },
    layout::{LayoutMode, calculate_layout_with_spec},
};

/// Only a frame that actually displayed the controls authorizes input to them.
pub(super) enum RenderedFrame {
    Resize,
    Profile(super::components::form::Viewport),
    Friend(super::components::form::Viewport),
    Settings(super::components::form::Viewport),
    Interactive { scroll: Option<u16> },
}

impl RenderedFrame {
    pub(super) fn input_context(
        self,
        app: &mut TuiApp,
    ) -> Option<super::components::props::InputContext> {
        match self {
            Self::Resize => None,
            Self::Settings(viewport) => {
                app.settings_rendered(viewport);
                Some(app.input_context())
            }
            Self::Friend(viewport) => {
                app.friend_rendered(viewport);
                Some(app.input_context())
            }
            Self::Profile(viewport) => {
                app.profile_rendered(viewport);
                Some(app.input_context())
            }
            Self::Interactive { scroll } => {
                if let Some(offset) = scroll {
                    app.set_rendered_scroll(offset);
                }
                Some(app.input_context())
            }
        }
    }
}

/// Renders one complete TUI frame from an immutable application snapshot.
pub(super) fn render(frame: &mut Frame, app: &TuiApp) -> RenderedFrame {
    let config = app.config();
    frame.render_widget(
        Block::new().style(Style::new().bg(config.theme.canvas)),
        frame.area(),
    );
    let mut spec = config.layout;
    let footer = app.footer_props();
    if frame.area().width >= spec.min_width {
        spec.footer_height = spec
            .footer_height
            .max(footer.contact_notice_height(frame.area().width, &config.theme));
    }
    let layout = calculate_layout_with_spec(frame.area(), app.focus, &spec);
    if layout.mode == LayoutMode::TooSmall {
        frame.render_widget(
            Paragraph::new(format!(
                "Terminal too small\nResize to at least {}×{}\nCtrl+C or q to quit",
                config.layout.min_width, config.layout.min_height
            ))
            .style(Style::new().fg(config.theme.text).bg(config.theme.canvas))
            .centered(),
            frame.area(),
        );
        return RenderedFrame::Resize;
    }
    if let Some(props) = app.settings_props() {
        return RenderedFrame::Settings(super::components::settings::render_settings(
            frame,
            frame.area(),
            props,
            &config.overlay,
            &config.theme,
        ));
    }
    if let Some(props) = app.friend_props() {
        return RenderedFrame::Friend(super::components::friend::render_friend(
            frame,
            frame.area(),
            props,
            &config.overlay,
            &config.theme,
        ));
    }
    if let Some(props) = app.profile_props() {
        return RenderedFrame::Profile(super::components::profile::render_profile(
            frame,
            frame.area(),
            props,
            &config.overlay,
            &config.theme,
        ));
    }
    if let Some(area) = layout.list {
        render_sidebar(
            frame,
            area,
            app.sidebar_props(),
            &config.sidebar,
            &config.theme,
        );
    }
    if let Some(area) = layout.chat {
        render_chat(frame, area, app.chat_props(), &config.chat, &config.theme);
    }
    let scroll = layout.details.map(|area| {
        render_details(
            frame,
            area,
            app.details_props(),
            &config.details,
            &config.theme,
        )
    });
    if let Some(area) = layout.footer {
        render_footer(frame, area, footer, &config.footer, &config.theme);
    }
    if let Some(error) = app.settings_error() {
        return RenderedFrame::Interactive {
            scroll: Some(render_settings_error(
                frame,
                frame.area(),
                error,
                &config.overlay,
                &config.theme,
            )),
        };
    }
    if app.overlay_open() {
        render_overlay(
            frame,
            frame.area(),
            app.overlay_props(),
            &config.overlay,
            &config.theme,
        );
    }
    RenderedFrame::Interactive { scroll }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::tui::{
        action::{Action, Panel},
        tests::contact,
    };

    fn sample_app() -> TuiApp {
        let contact = contact(6);
        let mut app = TuiApp::demo();
        app.apply_command(crate::tui::UiCommand::ContactsReplaced(vec![contact]));
        app
    }

    #[test]
    fn narrow_contact_menu_identifies_the_exact_removal_target_without_details() {
        let mut row = crate::tui::tests::verified_contact(6);
        let mut linked = contact(7).devices.remove(0);
        linked.grant.contact = row.id();
        linked.role = Some(crate::domain::account_profile::ProfileRole::Linked);
        row.devices.push(linked);
        let mut app = TuiApp::demo();
        app.apply_command(crate::tui::UiCommand::ContactsReplaced(vec![row]));
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(4));
        app.update(Action::Activate);
        let label = "Linked #7";
        assert!(render_text(&app, 120, 26).contains("Linked #7 · 2 of 2"));
        app.update(Action::FocusList);
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(5));
        app.update(Action::Activate);
        for width in [40, 80, 119] {
            let text = render_text(&app, width, 13);
            assert!(
                text.contains("Remove only this device?") && text.contains(label),
                "{text}"
            );
            assert!(!text.contains(crate::tui::tests::ENDPOINT));
        }
    }

    #[test]
    fn narrow_refusal_stays_visible_when_a_sibling_is_available() {
        use crate::tui::{DeliveryState, UiCommand};
        let mut app = TuiApp::demo();
        let mut row = crate::tui::tests::verified_contact(6);
        let mut linked = contact(7).devices.remove(0);
        linked.grant.contact = row.id();
        linked.connection_state = crate::domain::connection::ContactConnectionState::Connected;
        linked.role = Some(crate::domain::account_profile::ProfileRole::Linked);
        row.devices.push(linked);
        let contact_id = row.id();
        let message_id = crate::protocol::MessageId::new([1; 16]);
        app.apply_command(UiCommand::ContactsReplaced(vec![row]));
        app.apply_command(UiCommand::OutgoingQueued {
            contact_id,
            message_id,
            sent_at_unix_ms: 0,
            body: "long text ".repeat(30),
        });
        app.apply_command(UiCommand::OutgoingSettled {
            contact_id,
            message_id,
            delivery: DeliveryState::UnknownContact,
        });
        app.update(Action::FocusNext);
        for height in [12, 13] {
            let text = render_text(&app, 40, height);
            assert!(!text.contains("Approval needed"));
            assert!(text.contains("long text"), "{text}");
            assert!(text.contains("This device has not approved you"), "{text}");
        }
    }

    #[test]
    fn all_rejected_still_allows_one_manual_submission() {
        let mut app = sample_app();
        let mut row = contact(6);
        row.approval_required = true;
        row.devices[0].connection_state =
            crate::domain::connection::ContactConnectionState::Connected;
        let id = row.id();
        app.apply_command(crate::tui::UiCommand::ContactsReplaced(vec![row]));
        app.update(Action::FocusNext);
        app.update(Action::EnterInsert);
        app.update(Action::Paste("try again".into()));
        assert!(render_text(&app, 120, 24).contains("Approval needed"));
        assert_eq!(app.take_effect(), None);
        app.update(Action::SubmitDraft);
        assert_eq!(
            app.take_effect(),
            Some(crate::tui::UiEffect::SendText {
                contact_id: id,
                body: "try again".into()
            })
        );
    }

    #[test]
    fn wide_render_contains_all_three_panel_titles() {
        let app = sample_app();
        let text = render_text(&app, 140, 36);
        let compact = app.data.contacts[0].compact_label();
        assert!(text.contains("Contacts"));
        assert!(text.contains(&compact));
        assert!(text.contains("Contact details"));
        assert!(text.contains("Ctrl+C Quit"));
        assert!(!text.contains("DEMO"));
        assert!(!text.contains("demo"));
        assert!(!text.contains("NORMAL"));
    }

    #[test]
    fn compact_footer_only_advertises_shortcuts_available_in_the_current_mode() {
        let mut app = sample_app();
        app.update(Action::FocusNext);
        let config = &app.config().footer;
        for width in [
            config.compact_hint_min_width,
            config.full_hint_min_width - 1,
        ] {
            assert!(render_text(&app, width, 16).contains("f Add friend"));
            app.update(Action::EnterInsert);
            let text = render_text(&app, width, 16);
            assert!(
                text.contains("Enter Send") && text.contains("Esc Normal"),
                "{text}"
            );
            assert!(
                !text.contains("f Add friend") && !text.contains("x Menu"),
                "{text}"
            );
            app.update(Action::ExitInsert);
        }
    }

    #[test]
    fn minimum_height_allows_scrolling_past_account_to_connection_details() {
        let mut app = sample_app();
        app.data.contacts[0] = crate::tui::tests::verified_contact(1);
        app.update(Action::FocusPrevious);
        let mut terminal = Terminal::new(TestBackend::new(120, 12)).unwrap();
        let mut draw = |app: &mut TuiApp| {
            let mut offset = RenderedFrame::Resize;
            terminal.draw(|frame| offset = render(frame, app)).unwrap();
            offset.input_context(app).expect("details visible");
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        let top = draw(&mut app);
        assert!(top.contains("Verified account"));
        assert!(!top.contains("Connected for"));
        app.update(Action::Navigate(1));
        draw(&mut app);
        assert_eq!(app.details_props().scroll, 1);
        for _ in 0..3 {
            app.update(Action::Page(1));
            draw(&mut app);
        }
        let bottom = draw(&mut app);
        assert!(bottom.contains("Connected for: unavailable"));
        assert!(bottom.contains("Connection: Not connected"));
        let end = app.details_props().scroll;
        app.update(Action::Navigate(-1));
        draw(&mut app);
        assert_eq!(app.details_props().scroll, end - 1);
        for _ in 0..3 {
            app.update(Action::Page(-1));
            draw(&mut app);
        }
        assert!(draw(&mut app).contains("Verified account"));
    }

    #[test]
    fn resize_prompt_never_dispatches_hidden_mode_changes_or_paste() {
        use crate::tui::{UiEffect, input::action_for_event};
        use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
        let mut app = TuiApp::demo();
        let mut send = |width, event| {
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            let mut rendered = RenderedFrame::Resize;
            terminal
                .draw(|frame| rendered = render(frame, &app))
                .unwrap();
            let action = action_for_event(rendered.input_context(&mut app), event);
            app.update(action.clone());
            (action, app.take_effect())
        };
        let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
        for ch in "2xjj".chars() {
            assert_eq!(send(39, key(KeyCode::Char(ch))), (Action::Noop, None));
        }
        assert_eq!(
            send(39, Event::Paste("hidden".into())),
            (Action::Noop, None)
        );
        for ch in "2xjj".chars() {
            send(40, key(KeyCode::Char(ch)));
        }
        assert_eq!(send(39, key(KeyCode::Enter)), (Action::Noop, None));
        assert!(send(40, key(KeyCode::Enter)).1.is_none());
        send(40, key(KeyCode::PageDown));
        assert_eq!(send(39, key(KeyCode::Char('y'))), (Action::Noop, None));
        assert!(matches!(
            send(40, key(KeyCode::Char('y'))).1,
            Some(UiEffect::SetTransportMode {
                mode: crate::network::chat::IrohPathMode::DirectOnly,
                ..
            })
        ));
        assert_eq!(send(39, key(KeyCode::Char('q'))).0, Action::Quit);
    }

    #[test]
    fn blocked_settings_stay_read_only_after_dismissal() {
        use crate::tui::{UiCommand, action::SidebarTab};
        for add_dialog in [false, true] {
            let mut app = TuiApp::demo();
            app.update(Action::SelectSidebarTab(SidebarTab::Relays));
            app.update(Action::OpenContextMenu);
            if add_dialog {
                app.update(Action::Navigate(3));
                app.update(Action::Activate);
                app.update(Action::Paste("https://relay.example".into()));
            } else {
                app.update(Action::Navigate(2));
            }
            app.apply_command(UiCommand::SettingsBlocked("Rollback failed".into()));
            app.update(Action::CloseOverlay);
            assert!(!app.overlay_open());
            app.update(Action::Activate);
            assert!(app.take_effect().is_none());
            for width in [40, 120] {
                let text = render_text(&app, width, 12);
                for phrase in [
                    "Active: auto",
                    "Saved mode unknown",
                    "Edits blocked",
                    "Recover and restart",
                ] {
                    assert!(text.contains(phrase), "{text}");
                }
            }
            app.update(Action::OpenContextMenu);
            let text = render_text(&app, 120, 24);
            assert!(text.contains("Saved mode unknown"), "{text}");
            assert!(!text.contains("saved auto"));
            assert!(!text.contains("edits save"));
            app.update(Action::Activate);
            assert!(app.take_effect().is_none());
        }
    }

    #[test]
    fn tiny_render_contains_only_resize_guidance() {
        for (width, height) in [(39, 11), (30, 8)] {
            let text = render_text(&sample_app(), width, height);
            assert!(text.contains("Terminal too small") && text.contains("40×12"));
            assert!(!text.contains("Contact details"));
        }
    }

    #[test]
    fn medium_and_narrow_layouts_render_without_panic() {
        let mut app = sample_app();
        let _ = render_text(&app, 100, 30);
        app.focus = Panel::Details;
        let _ = render_text(&app, 100, 30);
        for focus in [Panel::List, Panel::Chat, Panel::Details] {
            app.focus = focus;
            let _ = render_text(&app, 70, 24);
        }
    }

    fn render_text(app: &TuiApp, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                render(frame, app);
            })
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }
}
