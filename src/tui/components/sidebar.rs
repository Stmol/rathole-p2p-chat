//! Contact and relay list renderer.
//!
//! The sidebar displays local contact/session state and relay configuration
//! rows. Selection and animation indexes come from borrowed props; this module
//! does not mutate application state or probe network reachability.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, List, ListItem, ListState, Paragraph, Scrollbar, ScrollbarState, Wrap,
    },
};

use crate::domain::relay::RelaySource;
use crate::tui::{
    action::SidebarTab,
    components::props::SidebarProps,
    config::SidebarConfig,
    model::{TransportMode, fit_peer_id},
    theme::{UiTheme, panel_block_with_theme},
};

/// Renders sidebar tabs and the selected contacts/relays list.
pub fn render_sidebar(
    frame: &mut Frame,
    area: Rect,
    props: SidebarProps<'_>,
    config: &SidebarConfig,
    theme: &UiTheme,
) {
    let block = panel_block_with_theme(theme, " List ", props.focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [tabs_area, list_area] =
        Layout::vertical([Constraint::Length(config.tab_height), Constraint::Min(1)]).areas(inner);

    frame.render_widget(
        Paragraph::new(tab_line(&props, theme)).style(Style::new().bg(theme.panel)),
        tabs_area,
    );
    frame.render_widget(
        Block::new()
            .borders(Borders::BOTTOM)
            .border_style(Style::new().fg(theme.muted)),
        Rect::new(tabs_area.x, tabs_area.y + 1, tabs_area.width, 1),
    );

    let list_area = padded_vertical(list_area, config.content_padding_y).unwrap_or(list_area);
    match props.tab {
        SidebarTab::Contacts => render_contacts(frame, list_area, &props, config, theme),
        SidebarTab::Relays => render_relays(frame, list_area, &props, config, theme),
    }
}

/// Renders the contacts/relays tab header row.
fn tab_line(props: &SidebarProps<'_>, theme: &UiTheme) -> Line<'static> {
    let contacts_style = tab_label_style(props.tab == SidebarTab::Contacts, theme);
    let relays_style = tab_label_style(props.tab == SidebarTab::Relays, theme);

    Line::from(vec![
        Span::raw(" "),
        Span::styled("Contacts", contacts_style),
        Span::styled("¹", Style::new().fg(theme.muted)),
        Span::raw(" "),
        Span::styled("Relays", relays_style),
        Span::styled("²", Style::new().fg(theme.muted)),
    ])
}

/// Returns the style for a tab label in its selected or unselected state.
fn tab_label_style(selected: bool, theme: &UiTheme) -> Style {
    if selected {
        Style::new().fg(theme.blue).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(theme.muted)
    }
}

/// Renders contact rows and their connection/unread markers.
fn render_contacts(
    frame: &mut Frame,
    area: Rect,
    props: &SidebarProps<'_>,
    config: &SidebarConfig,
    theme: &UiTheme,
) {
    if props.contacts.is_empty() {
        frame.render_widget(
            Paragraph::new("No contacts — f to add a friend")
                .style(Style::new().fg(theme.muted).bg(theme.panel))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }

    let columns = usize::from(area.width)
        .saturating_sub(usize::from(has_scrollbar(area, props.contacts.len())));
    let items: Vec<ListItem> = props
        .contacts
        .iter()
        .map(|contact| {
            let (glyph, color) = connection_marker(
                contact.connection_state(),
                props.connecting_frame,
                config,
                theme,
            );
            let marker = Span::styled(format!("{glyph} "), Style::new().fg(color));
            let unread = if contact.unread_count == 0 {
                String::new()
            } else {
                format!(" ({})", contact.unread_count)
            };
            let hint = contact
                .account_id
                .map(|account| {
                    let npub = account.npub();
                    let prefix: String = npub
                        .strip_prefix("npub1")
                        .expect("canonical account npub")
                        .chars()
                        .take(config.account_prefix_length)
                        .collect();
                    format!(" @{prefix}")
                })
                .unwrap_or_default();
            let available = columns.saturating_sub(marker.width() + unread.len() + hint.len());
            let mut label = contact.compact_label();
            while Span::raw(label.as_str()).width() > available {
                label = fit_peer_id(contact.label(), label.chars().count() - 1);
            }
            label.push_str(&unread);
            ListItem::new(Line::from(vec![
                marker,
                Span::styled(label, Style::new().fg(theme.text)),
                Span::styled(hint, Style::new().fg(theme.muted)),
            ]))
        })
        .collect();

    render_selectable_list(frame, area, items, props.selected, theme)
}

/// Maps the local connection state to its row glyph and colour.
fn connection_marker(
    state: crate::domain::connection::ContactConnectionState,
    connecting_frame: usize,
    config: &SidebarConfig,
    theme: &UiTheme,
) -> (&'static str, ratatui::style::Color) {
    use crate::domain::connection::ContactConnectionState;
    match state {
        ContactConnectionState::Connected => (config.active_glyph, theme.green),
        ContactConnectionState::Connecting => (
            config.connecting_glyphs[connecting_frame % config.connecting_glyphs.len()],
            theme.amber,
        ),
        ContactConnectionState::NotConnected => (config.inactive_glyph, theme.muted),
    }
}

/// Renders relay rows with source and local enabled-state labels.
fn render_relays(
    frame: &mut Frame,
    area: Rect,
    props: &SidebarProps<'_>,
    config: &SidebarConfig,
    theme: &UiTheme,
) {
    let area = if let TransportMode::Blocked(active) = props.transport_mode {
        let warning = format!(
            "Active: {}\n{}",
            active.as_str(),
            super::relay_policy::BLOCKED
        );
        let rows = u16::try_from(warning.lines().count()).expect("static settings warning");
        let [banner, rows] =
            Layout::vertical([Constraint::Length(rows), Constraint::Min(1)]).areas(area);
        frame.render_widget(
            Paragraph::new(warning).style(Style::new().fg(theme.amber)),
            banner,
        );
        rows
    } else {
        area
    };
    let [header, area] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    frame.render_widget(
        Paragraph::new("x Iroh chat · n Nostr").style(Style::new().fg(theme.green)),
        header,
    );
    if props.relays.is_empty() {
        frame.render_widget(
            Paragraph::new("No relays configured")
                .style(Style::new().fg(theme.muted).bg(theme.panel)),
            area,
        );
        return;
    }

    let items: Vec<ListItem> = props
        .relays
        .iter()
        .map(|relay| {
            let (dot, color) = if relay.enabled {
                (config.active_glyph, theme.green)
            } else {
                (config.inactive_glyph, theme.muted)
            };
            let source = match relay.source {
                RelaySource::BuiltIn => "built-in",
                RelaySource::User => "user",
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{dot} #{} ", relay.id + 1), Style::new().fg(color)),
                Span::styled(
                    compact_relay_host(&relay.origin),
                    Style::new().fg(theme.text),
                ),
                Span::styled(format!(" {source}"), Style::new().fg(theme.muted)),
            ]))
        })
        .collect();

    render_selectable_list(frame, area, items, props.selected, theme)
}

fn has_scrollbar(area: Rect, item_count: usize) -> bool {
    item_count > usize::from(area.height) && area.width > 0
}

/// Draws one scrollable, selection-aware list with the clamped index applied.
fn render_selectable_list(
    frame: &mut Frame,
    area: Rect,
    items: Vec<ListItem>,
    selected: usize,
    theme: &UiTheme,
) {
    let item_count = items.len();
    let list = List::new(items)
        .style(Style::new().fg(theme.text).bg(theme.panel))
        .highlight_style(
            Style::new()
                .fg(theme.text)
                .bg(theme.blue)
                .add_modifier(Modifier::BOLD),
        );
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(list, area, &mut state);

    if has_scrollbar(area, item_count) {
        let mut scrollbar_state = ScrollbarState::new(item_count)
            .position(selected)
            .viewport_content_length(area.height as usize);
        frame.render_stateful_widget(
            Scrollbar::new(ratatui::widgets::ScrollbarOrientation::VerticalRight),
            area,
            &mut scrollbar_state,
        );
    }
}

/// Insets the area vertically, returning `None` when nothing would remain.
fn padded_vertical(area: Rect, padding: u16) -> Option<Rect> {
    let height = area.height.saturating_sub(padding.saturating_mul(2));
    if height == 0 || area.width == 0 {
        return None;
    }
    Some(Rect::new(
        area.x,
        area.y.saturating_add(padding),
        area.width,
        height,
    ))
}

/// Removes the scheme and trailing dot for compact relay-row display.
pub(crate) fn compact_relay_host(url: &str) -> String {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    without_scheme.trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    use super::*;
    use crate::{
        tui::tests::contact,
        tui::{
            action::SidebarTab, components::props::SidebarProps, config::UiConfig,
            model::RelayView, theme::UiTheme,
        },
    };

    #[test]
    fn empty_contacts_explain_how_to_add_a_friend() {
        let text = render_sidebar_props(
            SidebarProps {
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                focused: true,
                tab: SidebarTab::Contacts,
                contacts: &[],
                relays: &[],
                selected: 0,
                connecting_frame: 0,
            },
            &UiConfig::default().sidebar,
            &UiTheme::default(),
            40,
            16,
        );
        assert!(text.contains("No contacts"));
        assert!(text.contains("f to add a friend"));
        assert!(!text.contains("demo"));
    }

    #[test]
    fn empty_contacts_wrap_when_sidebar_is_narrow() {
        let text = render_sidebar_props(
            SidebarProps {
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                focused: true,
                tab: SidebarTab::Contacts,
                contacts: &[],
                relays: &[],
                selected: 0,
                connecting_frame: 0,
            },
            &UiConfig::default().sidebar,
            &UiTheme::default(),
            18,
            16,
        );
        let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
        assert!(
            lines.iter().any(|line| line.contains("No contacts")),
            "missing wrapped empty-state copy in:\n{text}"
        );
        assert!(
            lines.iter().any(|line| line.contains("add a friend")),
            "missing wrapped empty-state hint in:\n{text}"
        );
    }

    #[test]
    fn empty_relays_explain_they_are_unconfigured() {
        let text = render_sidebar_props(
            SidebarProps {
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                focused: false,
                tab: SidebarTab::Relays,
                contacts: &[],
                relays: &[],
                selected: 0,
                connecting_frame: 0,
            },
            &UiConfig::default().sidebar,
            &UiTheme::default(),
            48,
            16,
        );
        assert!(text.contains("No relays configured"));
    }

    #[test]
    fn relays_show_built_in_label_when_present() {
        let relays = [RelayView {
            id: 0,
            origin: "https://relay.example.test".into(),
            source: RelaySource::BuiltIn,
            enabled: true,
        }];
        let text = render_sidebar_props(
            SidebarProps {
                focused: false,
                tab: SidebarTab::Relays,
                contacts: &[],
                relays: &relays,
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                selected: 0,
                connecting_frame: 0,
            },
            &UiConfig::default().sidebar,
            &UiTheme::default(),
            48,
            16,
        );
        assert!(text.contains("built-in"));
    }

    #[test]
    fn contacts_row_shows_local_label() {
        let contact = contact(4);
        let text = render_sidebar_props(
            SidebarProps {
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                focused: true,
                tab: SidebarTab::Contacts,
                contacts: std::slice::from_ref(&contact),
                relays: &[],
                selected: 0,
                connecting_frame: 0,
            },
            &UiConfig::default().sidebar,
            &UiTheme::default(),
            40,
            16,
        );
        assert!(text.contains(&contact.compact_label()));
        assert!(!text.contains("presence"));
    }

    #[test]
    fn approved_devices_share_one_label_and_account_hint() {
        let mut row = contact(4);
        row.account_id = Some(crate::tui::tests::account_id());
        let mut device = contact(5).devices.remove(0);
        device.grant.contact = row.id();
        row.devices.push(device);
        let contacts = [row];
        let config = UiConfig::default();
        let text = render_sidebar_props(
            SidebarProps {
                focused: true,
                tab: SidebarTab::Contacts,
                contacts: &contacts,
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                relays: &[],
                selected: 0,
                connecting_frame: 0,
            },
            &config.sidebar,
            &config.theme,
            config.layout.sidebar_width,
            16,
        );
        assert_eq!(text.matches("Contact 4 @uy8jwk").count(), 1, "{text}");
    }

    #[test]
    fn unread_device_rows_reserve_the_account_hint_and_scrollbar() {
        let config = UiConfig::default();
        let mut contacts: Vec<_> = (1..=12).map(contact).collect();
        use crate::domain::contact::{Alias, ContactKind, LocalContact};
        assert!(Alias::new("Bob\u{1b}[m".into()).is_err());
        contacts[0] = crate::tui::ContactView::new(
            LocalContact {
                id: contacts[0].id(),
                alias: Some(Alias::new("A sufficiently long local label".into()).unwrap()),
                kind: ContactKind::Verified(crate::tui::tests::account_id()),
            },
            contacts[0].devices.clone(),
            false,
            &contacts[0].devices[0].peer_id,
        );
        contacts[0].unread_count = 1;
        for (count, peer_width) in [(1, 14), (12, 13)] {
            let text = render_sidebar_props(
                SidebarProps {
                    focused: true,
                    tab: SidebarTab::Contacts,
                    contacts: &contacts[..count],
                    transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                    relays: &[],
                    selected: 0,
                    connecting_frame: 0,
                },
                &config.sidebar,
                &config.theme,
                config.layout.sidebar_width,
                12,
            );
            let peer = fit_peer_id(contacts[0].label(), peer_width);
            assert!(text.contains(&format!("{peer} (1) @uy8jwk")), "{text}");
        }
    }

    #[test]
    fn contacts_row_includes_unread_count_only_when_nonzero() {
        let mut contact = contact(4);
        contact.unread_count = 2;
        let text = render_sidebar_props(
            SidebarProps {
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                focused: true,
                tab: SidebarTab::Contacts,
                contacts: std::slice::from_ref(&contact),
                relays: &[],
                selected: 0,
                connecting_frame: 0,
            },
            &UiConfig::default().sidebar,
            &UiTheme::default(),
            48,
            16,
        );
        assert!(text.contains("(2)"));
    }

    #[test]
    fn connecting_marker_cycles_through_four_positions() {
        let config = UiConfig::default().sidebar;
        let theme = UiTheme::default();
        let frames: Vec<&str> = (0..config.connecting_glyphs.len())
            .map(|frame| {
                connection_marker(
                    crate::domain::connection::ContactConnectionState::Connecting,
                    frame,
                    &config,
                    &theme,
                )
                .0
            })
            .collect();

        assert_eq!(frames, config.connecting_glyphs);
        assert_eq!(
            connection_marker(
                crate::domain::connection::ContactConnectionState::Connecting,
                config.connecting_glyphs.len(),
                &config,
                &theme,
            )
            .0,
            config.connecting_glyphs[0]
        );
    }

    #[test]
    fn tabs_join_labels_and_superscript_shortcuts() {
        let text = render_sidebar_props(
            SidebarProps {
                transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                focused: true,
                tab: SidebarTab::Contacts,
                contacts: &[],
                relays: &[],
                selected: 0,
                connecting_frame: 0,
            },
            &UiConfig::default().sidebar,
            &UiTheme::default(),
            30,
            16,
        );

        assert!(text.contains("Contacts¹"));
        assert!(text.contains("Relays²"));
    }

    #[test]
    fn shortcut_colors_are_muted_for_both_tab_states() {
        for tab in [SidebarTab::Contacts, SidebarTab::Relays] {
            let buffer = render_sidebar_props_buffer(
                SidebarProps {
                    focused: true,
                    tab,
                    transport_mode: TransportMode::Saved(crate::network::chat::IrohPathMode::Auto),
                    contacts: &[],
                    relays: &[],
                    selected: 0,
                    connecting_frame: 0,
                },
                &UiConfig::default().sidebar,
                &UiTheme::default(),
                30,
                16,
            );

            let theme = UiTheme::default();
            assert_eq!(foreground_for_symbol(&buffer, "¹"), Some(theme.muted));
            assert_eq!(foreground_for_symbol(&buffer, "²"), Some(theme.muted));
        }
    }

    fn render_sidebar_props(
        props: SidebarProps<'_>,
        config: &crate::tui::config::SidebarConfig,
        theme: &UiTheme,
        width: u16,
        height: u16,
    ) -> String {
        buffer_to_string(&render_sidebar_props_buffer(
            props, config, theme, width, height,
        ))
    }

    fn render_sidebar_props_buffer(
        props: SidebarProps<'_>,
        config: &crate::tui::config::SidebarConfig,
        theme: &UiTheme,
        width: u16,
        height: u16,
    ) -> ratatui::buffer::Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| render_sidebar(frame, frame.area(), props, config, theme))
            .expect("draw");
        terminal.backend().buffer().clone()
    }

    fn foreground_for_symbol(buffer: &ratatui::buffer::Buffer, symbol: &str) -> Option<Color> {
        buffer
            .content()
            .iter()
            .find(|cell| cell.symbol() == symbol)
            .map(|cell| cell.fg)
    }

    fn buffer_to_string(buffer: &ratatui::buffer::Buffer) -> String {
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
