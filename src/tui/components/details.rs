//! Contact-session and relay-configuration detail panel.
//!
//! The panel renders configuration and local session observations only. It makes
//! no reachability claim: relay rows show local enabled state, and contact rows
//! show the selected path and recovery schedule that the session published.

use std::time::Duration;

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Paragraph, Widget, Wrap},
};

use crate::domain::{
    connection::{ContactConnectionState, SelectedPath, format_connection_duration},
    relay::RelaySource,
};
use crate::network::chat::IrohPathMode;
use crate::tui::{
    action::SidebarTab,
    components::sidebar::compact_relay_host,
    components::{
        props::DetailsProps,
        relay_policy::{DIRECT_LIMITS, HOME_RELAYS},
    },
    config::DetailsConfig,
    model::{DeviceView, TransportMode},
    theme::{UiTheme, panel_block_with_theme},
};

/// Text shown for a value the session has not observed yet.
const UNAVAILABLE: &str = "unavailable";
/// Text shown while a value is still being derived for the current session.
const DETECTING: &str = "detecting";

/// Returns the actual offset after clipping to the wrapped document. The
/// caller commits it after drawing so reverse navigation responds immediately.
pub fn render_details(
    frame: &mut Frame,
    area: Rect,
    props: DetailsProps<'_>,
    config: &DetailsConfig,
    theme: &UiTheme,
) -> u16 {
    let title = match props.tab {
        SidebarTab::Contacts => " Contact details ",
        SidebarTab::Relays => " Iroh chat · n Nostr ",
    };
    let block = panel_block_with_theme(theme, title, props.focused);
    let inner = block.inner(area).inner(Margin::new(
        config.content_padding_x,
        config.content_padding_y,
    ));
    frame.render_widget(block, area);

    let text = match props.tab {
        SidebarTab::Contacts => contact_details(&props, theme),
        SidebarTab::Relays => relay_details(&props, theme),
    };

    render_document(frame, inner, text, props.scroll, theme)
}

/// Clamp scrolling for wrapped, nonblank details and settings diagnostics.
pub(super) fn render_document(
    frame: &mut Frame,
    inner: Rect,
    text: Text<'_>,
    offset: u16,
    theme: &UiTheme,
) -> u16 {
    let paragraph = Paragraph::new(text)
        .style(Style::new().bg(theme.panel))
        .wrap(Wrap { trim: false });
    if offset == 0 || inner.is_empty() {
        frame.render_widget(paragraph, inner);
        return 0;
    }
    // Details contain no blank rows. Probe the last visible row with the
    // same wrapping rules. On resize the document may shrink by many rows.
    let row = Rect::new(0, 0, inner.width, 1);
    let mut buffer = Buffer::empty(row);
    let mut paragraph = paragraph;
    let mut low = 0;
    let mut high = offset;
    let mut scroll = high;
    while low < high {
        let last = scroll.saturating_add(inner.height - 1);
        paragraph = paragraph.scroll((last, 0));
        (&paragraph).render(row, &mut buffer);
        if buffer.content().iter().any(|cell| cell.symbol() != " ") {
            low = scroll;
            buffer.reset();
        } else {
            high = scroll - 1;
        }
        scroll = low + (high - low).div_ceil(2);
    }
    frame.render_widget(paragraph.scroll((scroll, 0)), inner);
    scroll
}

fn contact_details(props: &DetailsProps<'_>, theme: &UiTheme) -> Text<'static> {
    let Some(row) = props.contact else {
        return Text::from(Line::from(Span::styled(
            "No contact selected",
            Style::new().fg(theme.muted),
        )));
    };
    let mut lines = vec![labeled(
        "Friend (d)",
        format!("#{} · {}", row.id().get(), row.compact_label()),
        theme.text,
        theme.muted,
    )];
    if let Some(account) = row.account_id {
        if let Some(name) = &row.public_name {
            lines.push(labeled(
                "Public name",
                format!("{:?}", name.as_str()),
                theme.text,
                theme.muted,
            ));
        }
        if let Some(status) = row.name_check_status() {
            lines.push(labeled(
                "Name check",
                status.to_owned(),
                theme.text,
                theme.muted,
            ));
        }
        if let Some(next) = row.refresh.and_then(|check| check.next) {
            lines.push(labeled(
                "Next eligible",
                super::form::date(next.as_secs()),
                theme.text,
                theme.muted,
            ));
        }
        lines.extend([
            labeled("Verified account", account.npub(), theme.text, theme.muted),
            labeled("NIP-05", row.address_status(), theme.text, theme.muted),
        ]);
    }
    let Some(contact) = row.devices.get(props.device_index) else {
        lines.push(Line::from("No approved devices"));
        return Text::from(lines);
    };
    lines.push(labeled(
        "Device",
        format!(
            "{} · {} of {}",
            contact.label(),
            props.device_index + 1,
            row.devices.len()
        ),
        theme.text,
        theme.muted,
    ));
    let (status, color) = match contact.connection_state {
        ContactConnectionState::Connected => ("Connected", theme.green),
        ContactConnectionState::Connecting => ("Connecting", theme.amber),
        ContactConnectionState::NotConnected => ("Not connected", theme.muted),
    };
    let (path_label, address_label, duration_label) = diagnostic_labels(
        contact.connection_state,
        &contact.selected_path,
        props.connected_for,
    );
    let recovery_lines = recovery_labels(contact, props.transport_mode.active(), theme);

    lines.extend([
        labeled_colored("Connection", status.to_owned(), color, theme.muted),
        labeled("Path", path_label, theme.text, theme.muted),
        // The configured mode is shown next to the observed path so the two are
        // never confused: the mode is local policy, the path is what Iroh uses.
        labeled(
            "Transport mode",
            props.transport_mode.active().display_label().to_owned(),
            theme.text,
            theme.muted,
        ),
        labeled("Address", address_label, theme.text, theme.muted),
        labeled("Connected for", duration_label, theme.text, theme.muted),
    ]);
    lines.extend(recovery_lines);
    Text::from(lines)
}

/// Builds the recovery rows of the contact panel.
///
/// Recovery rows are shown only while the session is not connected and the
/// transport is actively retrying or has already failed at least once. A
/// connected contact therefore keeps the panel focused on the observed path, and
/// a never-attempted contact shows no empty recovery rows.
///
/// The countdown is derived from the stored absolute deadline on every frame, so
/// it stays accurate without a dedicated tick.
fn recovery_labels(
    contact: &DeviceView,
    mode: IrohPathMode,
    theme: &UiTheme,
) -> Vec<Line<'static>> {
    if contact.connection_state == ContactConnectionState::Connected {
        return Vec::new();
    }
    let recovery = &contact.recovery;
    if recovery.dial_failures == 0 && !recovery.is_retrying() {
        return Vec::new();
    }
    let mut lines = vec![labeled(
        "Attempts",
        recovery.dial_failures.to_string(),
        theme.text,
        theme.muted,
    )];
    if let Some(remaining) = recovery.retry_in() {
        lines.push(labeled(
            "Next attempt",
            format!("in {}s", remaining.as_secs().max(1)),
            theme.text,
            theme.muted,
        ));
    }
    if let Some(error) = recovery.last_dial_error.as_deref() {
        lines.push(labeled(
            "Last error",
            error.to_owned(),
            theme.text,
            theme.muted,
        ));
        if mode == IrohPathMode::DirectOnly {
            #[cfg(target_os = "macos")]
            lines.push(Line::from(Span::styled(
                "Check macOS for an incoming connection prompt.",
                Style::new().fg(theme.amber),
            )));
            lines.push(Line::from(Span::styled(
                "For relay access, select Auto in Relays on both clients.",
                Style::new().fg(theme.amber),
            )));
        }
    }
    lines
}

/// Formats state-dependent Path / Address / Connected-for values for the details panel.
fn diagnostic_labels(
    state: ContactConnectionState,
    selected_path: &SelectedPath,
    connected_for: Option<Duration>,
) -> (String, String, String) {
    match state {
        ContactConnectionState::Connecting => (
            DETECTING.to_owned(),
            UNAVAILABLE.to_owned(),
            UNAVAILABLE.to_owned(),
        ),
        ContactConnectionState::NotConnected => (
            UNAVAILABLE.to_owned(),
            UNAVAILABLE.to_owned(),
            UNAVAILABLE.to_owned(),
        ),
        ContactConnectionState::Connected => {
            let path = selected_path.kind.display_label().to_owned();
            let address = selected_path
                .remote_address
                .clone()
                .unwrap_or_else(|| UNAVAILABLE.to_owned());
            let duration = connected_for
                .map(format_connection_duration)
                .unwrap_or_else(|| UNAVAILABLE.to_owned());
            (path, address, duration)
        }
    }
}

/// Builds the relay panel: transport mode plus the selected relay's configuration.
///
/// The panel deliberately reports configuration, not reachability. Per-relay
/// connection state is not claimed here because the transport does not yet
/// observe it; showing an unverified status would be worse than showing none.
fn relay_details(props: &DetailsProps<'_>, theme: &UiTheme) -> Text<'static> {
    let mut lines = vec![labeled(
        "Transport",
        props.transport_mode.active().display_label().to_owned(),
        theme.text,
        theme.muted,
    )];
    if let TransportMode::Temporary { saved, .. } = props.transport_mode {
        lines.push(Line::styled(
            format!("Temporary · saved {} · launch override", saved.as_str()),
            theme.amber,
        ));
    }
    if let TransportMode::Blocked(_) = props.transport_mode {
        lines.extend(
            super::relay_policy::BLOCKED
                .lines()
                .map(|line| Line::styled(line, theme.amber)),
        );
    }
    lines.extend([
        Line::styled(HOME_RELAYS, theme.text),
        Line::styled(DIRECT_LIMITS, theme.amber),
    ]);
    let Some(relay) = props.relay else {
        lines.push(Line::from(Span::styled(
            "No relay selected",
            Style::new().fg(theme.muted),
        )));
        return Text::from(lines);
    };
    let source = match relay.source {
        RelaySource::BuiltIn => "built-in",
        RelaySource::User => "user",
    };
    let enabled = if relay.enabled { "yes" } else { "no" };
    let enabled_color = if relay.enabled {
        theme.green
    } else {
        theme.muted
    };
    lines.extend([
        labeled(
            "Hostname",
            compact_relay_host(&relay.origin),
            theme.text,
            theme.muted,
        ),
        labeled(
            "Origin",
            format!("#{} {}", relay.id + 1, relay.origin),
            theme.text,
            theme.muted,
        ),
        labeled_colored("Source", source.to_owned(), theme.amber, theme.muted),
        labeled_colored("Enabled", enabled.to_owned(), enabled_color, theme.muted),
    ]);
    Text::from(lines)
}

fn labeled(
    label: &str,
    value: String,
    color: ratatui::style::Color,
    muted: ratatui::style::Color,
) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}: "), Style::new().fg(muted)),
        Span::styled(value, Style::new().fg(color)),
    ])
}

fn labeled_colored(
    label: &str,
    value: String,
    color: ratatui::style::Color,
    muted: ratatui::style::Color,
) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}: "), Style::new().fg(muted)),
        Span::styled(value, Style::new().fg(color).add_modifier(Modifier::BOLD)),
    ])
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::{
        domain::{
            connection::{ContactConnectionState, ContactRecovery, SelectedPath, SelectedPathKind},
            relay::RelaySource,
        },
        tui::tests::contact,
        tui::{
            action::SidebarTab, components::props::DetailsProps, config::UiConfig,
            model::RelayView, theme::UiTheme,
        },
    };

    #[test]
    fn grouped_status_does_not_transfer_a_live_path_to_the_other_device() {
        let mut row = crate::tui::tests::verified_contact(1);
        row.devices[0].connection_state = ContactConnectionState::Connecting;
        let mut linked = contact(2).devices.remove(0);
        linked.grant.contact = row.id();
        linked.role = Some(crate::domain::account_profile::ProfileRole::Linked);
        linked.connection_state = ContactConnectionState::Connected;
        linked.selected_path =
            SelectedPath::new(SelectedPathKind::Relay, Some("relay.example".into()));
        row.devices.push(linked);
        assert_eq!(row.connection_state(), ContactConnectionState::Connected);
        for index in [0, 1] {
            let text = render_details_text(
                DetailsProps {
                    device_index: index,
                    focused: true,
                    tab: SidebarTab::Contacts,
                    contact: Some(&row),
                    relay: None,
                    transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                    connected_for: Some(Duration::from_secs(31)),
                    scroll: 0,
                },
                &UiConfig::default().details,
                &UiTheme::default(),
                80,
                20,
            );
            let expected = ["Device: Primary #1 · 1 of 2", "Device: Linked #2 · 2 of 2"][index];
            assert!(text.contains(expected), "{text}");
            assert_eq!(text.contains("relay.example"), index == 1);
            assert_eq!(text.contains("00:00:31"), index == 1);
        }
        row.devices[1].connection_state = ContactConnectionState::NotConnected;
        assert_eq!(row.connection_state(), ContactConnectionState::Connecting);
    }

    #[test]
    fn independent_contact_shows_local_label_and_connection_status() {
        let mut contact = contact(4);
        contact.devices[0].connection_state = ContactConnectionState::Connected;
        contact.devices[0].selected_path = SelectedPath::new(
            SelectedPathKind::DirectIp,
            Some("ip:192.0.2.10:44321".into()),
        );
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                connected_for: Some(Duration::from_secs(197)),
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            80,
            20,
        );
        assert!(text.contains("Independent #"));
        assert!(!text.contains("Verified account"));
        assert!(text.contains("Connection"));
        assert!(text.contains("Connected"));
        assert!(text.contains("Path: Direct IP"));
        assert!(text.contains("Address: ip:192.0.2.10:44321"));
        assert!(text.contains("Connected for: 00:03:17"));
        assert!(!text.contains("Online"));
        assert!(!text.contains("Offline"));
        assert!(!text.contains("presence"));
    }

    #[test]
    fn approved_contact_displays_full_account_and_device_label_without_endpoint() {
        let contact = crate::tui::tests::verified_contact(9).with_profile(
            Some(crate::domain::contact::Alias::new("amy@example.org".into()).unwrap()),
            None,
        );
        let account = crate::tui::tests::account_id();
        let config = UiConfig::default();
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: true,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::DirectOnly),
                connected_for: None,
                scroll: 0,
            },
            &config.details,
            &config.theme,
            config.layout.details_width,
            24,
        );
        let compact: String = text.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        assert!(compact.contains("Publicnameamyexampleorg"), "{text}");
        assert!(compact.contains("NIP05Noaddresslinked"), "{text}");
        assert!(text.contains("Verified account"));
        assert!(compact.contains(&account.npub()), "{text}");
        assert!(text.contains("Primary #9"));
        assert!(!compact.contains(crate::tui::tests::ENDPOINT), "{text}");
    }

    #[test]
    fn details_show_detecting_while_connecting() {
        let mut contact = contact(5);
        contact.devices[0].connection_state = ContactConnectionState::Connecting;
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                connected_for: None,
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            80,
            20,
        );
        assert!(text.contains("Path: detecting"));
        assert!(text.contains("Address: unavailable"));
        assert!(text.contains("Connected for: unavailable"));
    }

    #[test]
    fn details_clear_diagnostics_when_not_connected() {
        let mut contact = contact(6);
        contact.devices[0].selected_path = SelectedPath::new(
            SelectedPathKind::Relay,
            Some("relay:https://stale.example".into()),
        );
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                connected_for: Some(Duration::from_secs(10)),
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            80,
            20,
        );
        assert!(text.contains("Path: unavailable"));
        assert!(text.contains("Address: unavailable"));
        assert!(text.contains("Connected for: unavailable"));
        assert!(!text.contains("Relay"));
        assert!(!text.contains("stale.example"));
    }

    /// Recovery rows must appear while a failed session keeps retrying.
    #[test]
    fn details_show_recovery_rows_while_retrying() {
        let mut contact = contact(8);
        contact.devices[0].recovery = ContactRecovery {
            dial_failures: 3,
            next_dial_at: Some(Instant::now() + Duration::from_secs(4)),
            last_dial_error: Some("connection dial timed out".to_owned()),
        };
        for transport_mode in [
            IrohPathMode::Auto,
            IrohPathMode::RelayOnly,
            IrohPathMode::DirectOnly,
        ] {
            for config in [UiConfig::default(), UiConfig::compact()] {
                let text = render_details_text(
                    DetailsProps {
                        device_index: 0,
                        focused: false,
                        tab: SidebarTab::Contacts,
                        contact: Some(&contact),
                        relay: None,
                        transport_mode: TransportMode::Saved(transport_mode),
                        connected_for: None,
                        scroll: 0,
                    },
                    &config.details,
                    &config.theme,
                    config.layout.details_width,
                    24 - config.layout.footer_height,
                );
                let content = text
                    .lines()
                    .map(|line| line.trim_matches('│').trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                assert!(content.contains("Attempts: 3"), "{text}");
                assert!(content.contains("Next attempt: in"), "{text}");
                assert!(
                    content.contains("Last error: connection dial timed out"),
                    "{text}"
                );
                let direct_only = transport_mode == IrohPathMode::DirectOnly;
                assert_eq!(
                    content.contains("Check macOS for an incoming connection prompt."),
                    direct_only && cfg!(target_os = "macos"),
                    "{text}"
                );
                assert_eq!(
                    content.contains("For relay access, select Auto in Relays on both clients."),
                    direct_only,
                    "{text}"
                );
            }
        }
    }

    /// Recovery rows must not appear for a connected session.
    #[test]
    fn details_hide_recovery_rows_when_connected() {
        let mut contact = contact(9);
        contact.devices[0].connection_state = ContactConnectionState::Connected;
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                connected_for: Some(Duration::from_secs(1)),
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            80,
            20,
        );
        assert!(!text.contains("Attempts:"));
        assert!(!text.contains("Next attempt:"));
    }

    /// A never-attempted contact must not render empty recovery rows.
    #[test]
    fn details_omit_recovery_rows_for_a_never_attempted_session() {
        let contact = contact(10);
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                connected_for: None,
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            80,
            20,
        );
        assert!(!text.contains("Attempts:"));
        assert!(!text.contains("Last error:"));
    }

    #[test]
    fn details_show_unknown_path_when_connected_without_selection() {
        let mut contact = contact(7);
        contact.devices[0].connection_state = ContactConnectionState::Connected;
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                connected_for: Some(Duration::from_secs(1)),
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            80,
            20,
        );
        assert!(text.contains("Path: Unknown"));
        assert!(text.contains("Address: unavailable"));
        assert!(text.contains("Connected for: 00:00:01"));
    }

    /// The relay panel must report configuration only, never a connectivity claim.
    #[test]
    fn relay_details_report_configuration_without_claiming_a_connection() {
        let relay = RelayView {
            id: 0,
            origin: "https://relay.example.test".into(),
            source: RelaySource::User,
            enabled: false,
        };
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Relays,
                contact: None,
                relay: Some(&relay),
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                connected_for: None,
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            36,
            20,
        );

        assert!(text.contains("Transport: Auto"));
        assert!(text.contains("Enabled: no"));
        let words = text
            .replace('│', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(words.contains(HOME_RELAYS), "{text}");
        assert!(words.contains(DIRECT_LIMITS), "{text}");
        // No reachability claim is made, because the transport does not observe
        // per-relay connection state yet.
        assert!(!text.contains("Connection"));
        assert!(!text.contains("Connected"));
    }

    /// The relay panel must explain that relays are unused in direct-only mode.
    #[test]
    fn relay_details_explain_disabled_relays_in_direct_only_mode() {
        let relay = RelayView {
            id: 0,
            origin: "https://relay.example.test".into(),
            source: RelaySource::BuiltIn,
            enabled: true,
        };
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Relays,
                contact: None,
                relay: Some(&relay),
                transport_mode: TransportMode::Saved(IrohPathMode::DirectOnly),
                connected_for: None,
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            48,
            20,
        );

        assert!(text.contains("Transport: Direct only"));
        assert!(text.contains("Direct only disables chat relays"));
        assert!(text.contains("beyond the LAN"));
    }

    /// The contact panel must show the configured mode next to the observed path.
    #[test]
    fn contact_details_show_the_configured_transport_mode() {
        let mut contact = contact(11);
        contact.devices[0].connection_state = ContactConnectionState::Connected;
        let text = render_details_text(
            DetailsProps {
                device_index: 0,
                focused: false,
                tab: SidebarTab::Contacts,
                contact: Some(&contact),
                relay: None,
                transport_mode: TransportMode::Saved(IrohPathMode::RelayOnly),
                connected_for: Some(Duration::from_secs(1)),
                scroll: 0,
            },
            &UiConfig::default().details,
            &UiTheme::default(),
            80,
            20,
        );

        assert!(text.contains("Transport mode: Relay only"));
        assert!(text.contains("Path: Unknown"));
    }

    fn render_details_text(
        props: DetailsProps<'_>,
        config: &crate::tui::config::DetailsConfig,
        theme: &UiTheme,
        width: u16,
        height: u16,
    ) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                render_details(frame, frame.area(), props, config, theme);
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
