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
    components::{render_chat, render_details, render_footer, render_overlay, render_sidebar},
    layout::{LayoutMode, calculate_layout_with_spec},
};

/// Renders one complete TUI frame from an immutable application snapshot.
pub fn render(frame: &mut Frame, app: &TuiApp) -> Option<u16> {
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
        return None;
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
    if app.overlay_open() {
        render_overlay(
            frame,
            frame.area(),
            app.overlay_props(),
            &config.overlay,
            &config.theme,
        );
    }
    scroll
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
            let mut offset = None;
            terminal.draw(|frame| offset = render(frame, app)).unwrap();
            app.set_details_scroll(offset.expect("details visible"));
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
