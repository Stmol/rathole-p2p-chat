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
    Interactive { scroll: Option<u16> },
}

impl RenderedFrame {
    pub(super) fn input_context(
        self,
        app: &mut TuiApp,
    ) -> Option<super::components::props::InputContext> {
        match self {
            Self::Resize => None,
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
    let layout = calculate_layout_with_spec(frame.area(), app.focus, &config.layout);
    if layout.mode == LayoutMode::TooSmall {
        frame.render_widget(
            Paragraph::new(format!(
                "Terminal too small — resize to at least {}×{}\nCtrl+C or q to quit",
                config.layout.min_width, config.layout.min_height
            ))
            .style(Style::new().fg(config.theme.text).bg(config.theme.canvas))
            .centered(),
            frame.area(),
        );
        return RenderedFrame::Resize;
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
        render_footer(
            frame,
            area,
            app.footer_props(),
            &config.footer,
            &config.theme,
        );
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
    use crate::{
        network::identity::peer_id_from_secret,
        tui::{
            action::{Action, Panel},
            model::{ContactView, short_peer_id},
        },
    };

    fn peer_id_for_test(byte: u8) -> crate::domain::identity::PeerId {
        peer_id_from_secret(&iroh::SecretKey::from_bytes(&[byte; 32]))
    }

    fn sample_app() -> TuiApp {
        let contact = ContactView::from_peer_id(peer_id_for_test(6));
        let mut app = TuiApp::demo();
        app.apply_command(crate::tui::UiCommand::ContactAdded(contact));
        app
    }

    #[test]
    fn wide_render_contains_all_three_panel_titles() {
        let app = sample_app();
        let text = render_text(&app, 140, 36);
        let compact = short_peer_id(&app.data.contacts[0].peer_id);
        assert!(text.contains("Contacts"));
        assert!(text.contains(&compact));
        assert!(text.contains("Contact details"));
        assert!(text.contains("Ctrl+C Quit"));
        assert!(!text.contains("DEMO"));
        assert!(!text.contains("demo"));
        assert!(!text.contains("NORMAL"));
    }

    #[test]
    fn minimum_height_allows_scrolling_past_both_ids_to_connection_details() {
        let mut app = sample_app();
        app.data.contacts[0].account_id = Some(crate::tui::tests::account_id());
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
        assert!(matches!(
            send(40, key(KeyCode::Enter)).1,
            Some(UiEffect::SetTransportMode(
                crate::network::chat::IrohPathMode::DirectOnly
            ))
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
        let text = render_text(&sample_app(), 39, 11);
        assert!(text.contains("Terminal too small"));
        assert!(!text.contains("Contact details"));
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
