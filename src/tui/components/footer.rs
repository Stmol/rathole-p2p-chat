//! Footer status and context-sensitive key hint renderer.

use ratatui::{
    Frame,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::tui::{
    action::{ChatMode, Panel, SidebarTab},
    components::props::FooterProps,
    config::FooterConfig,
    theme::UiTheme,
};

/// Renders the current status message or a width-appropriate key hint.
pub fn render_footer(
    frame: &mut Frame,
    area: ratatui::layout::Rect,
    props: FooterProps<'_>,
    config: &FooterConfig,
    theme: &UiTheme,
) {
    let line = props
        .status
        .map(|status| {
            Line::from(Span::styled(
                status.to_owned(),
                Style::new().fg(theme.amber),
            ))
        })
        .unwrap_or_else(|| footer_hint(&props, area.width, config, theme));
    frame.render_widget(
        Paragraph::new(line).style(Style::new().bg(theme.canvas)),
        area,
    );
}

/// Builds the full, compact, or hidden footer hint for the available width.
pub(crate) fn footer_hint(
    props: &FooterProps<'_>,
    width: u16,
    config: &FooterConfig,
    theme: &UiTheme,
) -> Line<'static> {
    let style = Style::new().fg(theme.muted);
    if width < config.compact_hint_min_width {
        Line::default()
    } else if props.focus == Panel::Chat && props.chat_mode == ChatMode::Insert {
        Line::styled(" Enter Send  Esc Normal  Ctrl+C Quit", style)
    } else {
        let full = width >= config.full_hint_min_width;
        let navigation = match (full, props.focus) {
            (false, _) => "",
            (true, Panel::List) => " j/k Select  1/2 Tabs  ",
            (true, Panel::Chat) => " j/k Scroll  i/Enter Insert  ",
            (true, Panel::Details) => " j/k Scroll  ",
        };
        let shortcuts = match props.sidebar_tab {
            SidebarTab::Relays => "n Nostr  p Profile  ",
            SidebarTab::Contacts if !full => "f Add friend  ",
            SidebarTab::Contacts => match props.focus {
                Panel::List => "f Add friend  d Details  p Profile  ",
                Panel::Chat => "",
                Panel::Details => "d Friend details  ",
            },
        };
        Line::styled(format!("{navigation}{shortcuts}x Menu  Ctrl+C Quit"), style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::config::UiConfig;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn relay_footer_fits_both_hint_widths_in_every_panel() {
        let config = UiConfig::compact();
        for width in [
            config.footer.compact_hint_min_width,
            config.footer.full_hint_min_width,
        ] {
            let mut terminal = Terminal::new(TestBackend::new(width, 1)).unwrap();
            for focus in [Panel::List, Panel::Chat, Panel::Details] {
                let props = FooterProps {
                    sidebar_tab: SidebarTab::Relays,
                    focus,
                    chat_mode: ChatMode::Normal,
                    status: None,
                };
                terminal
                    .draw(|frame| {
                        render_footer(frame, frame.area(), props, &config.footer, &config.theme)
                    })
                    .unwrap();
                let line: String = terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect();
                assert!(
                    line.contains("n Nostr") && line.contains("p Profile"),
                    "{line}"
                );
                assert!(line.trim_end().ends_with("Ctrl+C Quit"), "{line}");
                assert!(
                    !line.contains("friend") && !line.contains("d Details"),
                    "{line}"
                );
            }
        }
    }
}
