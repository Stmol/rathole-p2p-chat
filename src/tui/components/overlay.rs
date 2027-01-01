//! Context menus and confirmation prompts.
//!
//! Overlay state is temporary presentation state. The renderer shows disabled
//! actions and validation errors from typed props, while `TuiApp` decides which
//! selection emits a command or effect.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
};

use crate::domain::contact::{ContactId, Grant};
use crate::network::chat::IrohPathMode;
use crate::tui::{
    action::{Panel, SidebarTab},
    components::{
        details::render_document,
        form::wrapped_notice,
        props::OverlayProps,
        relay_policy::{HOME_RELAYS, mode_notice},
        state::SettingsError,
    },
    config::OverlayConfig,
    model::{ContactView, TransportMode},
    theme::UiTheme,
};

/// Action available from a context menu or confirmation modal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum MenuAction {
    Profile,
    AddFriend,
    FriendDetails,
    /// Requests a fresh connection, including when a live path appears stuck.
    Reconnect(Grant),
    InspectDevice(Grant),
    RemoveDevice(Grant, String),
    RemoveContact(ContactId),
    /// Applies a transport mode by rebuilding the endpoint.
    SetTransportMode(IrohPathMode),
    Nostr,
    ToggleRelay(usize),
    /// Opens the relay URL input modal.
    AddRelay,
    /// Removes a user-configured relay.
    RemoveRelay(usize),
    /// Clears the in-memory transcript for one contact.
    ClearChat(ContactId),
}

/// Context-menu entries and the highlighted entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ContextMenu {
    pub device_label: Option<String>,
    pub revision: crate::domain::relay::SettingsRevision,
    /// `(action, label, enabled)` entries in render order.
    pub actions: Vec<(MenuAction, &'static str, bool)>,
    /// Index of the highlighted entry.
    pub selected: usize,
}

/// Currently visible modal/overlay state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Overlay {
    /// Context menu for the focused panel.
    Context(ContextMenu),
    /// Confirmation prompt for a state-changing or destructive menu action.
    Confirm {
        /// Action awaiting confirmation.
        action: MenuAction,
        /// Whether the confirmation choice is selected rather than cancellation.
        confirm_selected: bool,
    },
}

impl Overlay {
    /// The active tab can change while a command is in flight.
    pub(crate) fn edits_settings(&self) -> bool {
        let edits = |action: &MenuAction| {
            matches!(
                action,
                MenuAction::SetTransportMode(_)
                    | MenuAction::Nostr
                    | MenuAction::AddRelay
                    | MenuAction::ToggleRelay(_)
                    | MenuAction::RemoveRelay(_)
            )
        };
        match self {
            Self::Context(menu) => menu.actions.iter().any(|(action, _, _)| edits(action)),
            Self::Confirm { action, .. } => edits(action),
        }
    }
}

/// Renders the active overlay over the base TUI frame.
pub fn render_overlay(
    frame: &mut Frame,
    area: Rect,
    props: OverlayProps<'_>,
    config: &OverlayConfig,
    theme: &UiTheme,
) {
    match props.overlay {
        Some(Overlay::Context(menu)) => render_context(frame, area, &props, menu, config, theme),
        Some(Overlay::Confirm {
            action,
            confirm_selected,
        }) => render_confirm(
            frame,
            area,
            action,
            props.contact,
            *confirm_selected,
            config,
            theme,
        ),
        None => {}
    }
}

pub(crate) fn render_settings_error(
    frame: &mut Frame,
    area: Rect,
    error: &SettingsError,
    config: &OverlayConfig,
    theme: &UiTheme,
) -> u16 {
    let rect = area.centered(
        Constraint::Length(config.settings_width),
        Constraint::Length(config.settings_height),
    );
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .title(" Settings warning ")
        .title_bottom(" j/k Scroll  Esc Close ")
        .style(Style::new().fg(theme.text).bg(theme.panel))
        .border_style(Style::new().fg(theme.amber));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    render_document(
        frame,
        inner,
        error.message.as_str().into(),
        error.scroll,
        theme,
    )
}

/// Leave space for the current-mode marker at the compact minimum width.
pub(crate) fn transport_menu_label(mode: IrohPathMode) -> &'static str {
    match mode {
        IrohPathMode::Auto => "Auto",
        IrohPathMode::RelayOnly => "Relay only",
        IrohPathMode::DirectOnly => "Direct only",
    }
}

/// Renders a context menu with disabled-state explanations.
fn render_context(
    frame: &mut Frame,
    area: Rect,
    props: &OverlayProps<'_>,
    menu: &ContextMenu,
    config: &OverlayConfig,
    theme: &UiTheme,
) {
    let title = match props.focus {
        Panel::List | Panel::Details => match props.sidebar_tab {
            SidebarTab::Contacts => "Contact actions",
            SidebarTab::Relays => "Iroh chat",
        },
        Panel::Chat => "Chat actions",
    };
    let items: Vec<ListItem> = menu
        .actions
        .iter()
        .map(|(action, label, enabled)| {
            let color = if !enabled {
                theme.muted
            } else if matches!(
                action,
                MenuAction::RemoveContact(_)
                    | MenuAction::RemoveDevice(..)
                    | MenuAction::RemoveRelay(_)
                    | MenuAction::ClearChat(_)
            ) {
                theme.danger
            } else {
                theme.text
            };
            let text = if *enabled {
                (*label).to_owned()
            } else {
                // Every disabled action states why it is unavailable, so a
                // greyed-out row never looks like a rendering glitch.
                let hint = match action {
                    MenuAction::RemoveContact(_)
                    | MenuAction::ClearChat(_)
                    | MenuAction::Reconnect(_) => "connection check in progress",
                    MenuAction::RemoveRelay(_) => "built-in",
                    MenuAction::SetTransportMode(_) => "current mode",
                    MenuAction::Profile
                    | MenuAction::AddFriend
                    | MenuAction::FriendDetails
                    | MenuAction::Nostr
                    | MenuAction::AddRelay
                    | MenuAction::InspectDevice(_)
                    | MenuAction::RemoveDevice(..)
                    | MenuAction::ToggleRelay(_) => "unavailable",
                };
                format!("{label} ({hint})")
            };
            ListItem::new(Line::from(Span::styled(text, Style::new().fg(color))))
        })
        .collect();
    let width = items.iter().fold(config.context_width, |width, item| {
        let columns =
            u16::try_from(item.width()).expect("static menu label fits terminal coordinates");
        width.max(columns.saturating_add(2))
    });
    let block = Block::bordered()
        .style(Style::new().fg(theme.text).bg(theme.panel))
        .border_style(Style::new().fg(theme.blue));
    let count = u16::try_from(items.len()).expect("bounded menu");
    let list = if props.sidebar_tab == SidebarTab::Relays && props.focus != Panel::Chat {
        let (saved, scope) = match props.transport_mode {
            TransportMode::Saved(mode) => (mode, " Mode and relay edits save "),
            TransportMode::Temporary { saved, .. } => (saved, " Temporary mode · Relays save "),
            TransportMode::Blocked(_) => {
                unreachable!("blocked settings cannot open the relay menu")
            }
        };
        let width = config.settings_width.min(area.width);
        let text = if matches!(
            menu.actions[menu.selected].0,
            MenuAction::SetTransportMode(_)
        ) {
            mode_notice(props.transport_mode)
        } else {
            HOME_RELAYS.to_owned()
        };
        let (notice, rows) = wrapped_notice(Line::from(text), width.saturating_sub(2).max(1));
        let height = count + rows + 2;
        let gap = config
            .vertical_padding
            .min(area.height.saturating_sub(height));
        let rect = area.centered(Constraint::Length(width), Constraint::Length(height + gap));
        let [list, _, help] = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length(gap),
            Constraint::Length(rows),
        ])
        .areas(block.inner(rect));
        let block = block
            .title(format!(" {title} · saved {} ", saved.as_str()))
            .title_bottom(Line::styled(scope, theme.green));
        frame.render_widget(Clear, rect);
        frame.render_widget(block, rect);
        frame.render_widget(notice.style(Style::new().fg(theme.amber)), help);
        list
    } else {
        let rect = modal_rect(area, width, count.saturating_add(config.menu_chrome_height));
        let inner = block.inner(rect);
        frame.render_widget(Clear, rect);
        let block = block.title(format!(" {title} "));
        let block = match &menu.device_label {
            Some(label) => block.title_bottom(label.as_str()),
            None => block,
        };
        frame.render_widget(block, rect);
        inner
    };
    let mut state = ListState::default().with_selected(Some(menu.selected));
    frame.render_stateful_widget(
        List::new(items).highlight_style(
            Style::new()
                .bg(theme.blue)
                .fg(theme.text)
                .add_modifier(Modifier::BOLD),
        ),
        list,
        &mut state,
    );
}

/// Renders the two-choice confirmation modal for a menu action.
fn render_confirm(
    frame: &mut Frame,
    area: Rect,
    action: &MenuAction,
    contact: Option<&ContactView>,
    confirm_selected: bool,
    config: &OverlayConfig,
    theme: &UiTheme,
) {
    let prompt = match action {
        MenuAction::RemoveContact(_) => "Remove contact and all devices?",
        MenuAction::RemoveDevice(..) => "Remove only this device?",
        MenuAction::InspectDevice(_) => {
            unreachable!("device inspection needs no confirmation")
        }
        MenuAction::RemoveRelay(_) => "Remove this relay?",
        MenuAction::ClearChat(_) => "Clear this chat?",
        MenuAction::ToggleRelay(_) | MenuAction::SetTransportMode(_) => "Apply this change?",
        MenuAction::Reconnect(_) => "Reconnect now?",
        MenuAction::Nostr | MenuAction::AddRelay => "Add this relay?",
        MenuAction::Profile | MenuAction::AddFriend | MenuAction::FriendDetails => "Confirm?",
    };
    let rect = modal_rect(area, config.confirmation_width, config.confirmation_height);
    frame.render_widget(Clear, rect);
    let block = Block::new()
        .borders(Borders::ALL)
        .title(" Confirm ")
        .style(Style::new().fg(theme.text).bg(theme.panel))
        .border_style(Style::new().fg(theme.blue));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let mut lines = vec![Line::from(prompt)];
    if let Some(row) = contact {
        let label = if row.account_id.is_some() || row.alias.is_some() {
            format!("#{} · {}", row.id().get(), row.compact_label())
        } else {
            row.compact_label()
        };
        lines.push(Line::styled(label, theme.amber));
    }
    if let MenuAction::RemoveDevice(_, label) = action {
        lines.push(Line::from(label.as_str()));
    }
    lines.push(Line::from(vec![
        Span::raw(" "),
        confirm_choice_span("Confirm", confirm_selected, true, theme),
        Span::raw("   "),
        confirm_choice_span("Cancel", !confirm_selected, false, theme),
    ]));
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(theme.panel)),
        inner,
    );
}

/// Builds one confirmation choice, styled by selection and destructiveness.
fn confirm_choice_span(
    label: &'static str,
    selected: bool,
    destructive: bool,
    theme: &UiTheme,
) -> Span<'static> {
    if selected {
        let fg = if destructive {
            theme.danger
        } else {
            theme.text
        };
        Span::styled(
            label,
            Style::new()
                .fg(fg)
                .bg(theme.blue)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(label, Style::new().fg(theme.muted))
    }
}

/// Centers a modal while clamping it to the available terminal rectangle.
fn modal_rect(area: Rect, preferred_width: u16, preferred_height: u16) -> Rect {
    let width = preferred_width.min(area.width.saturating_sub(2)).max(1);
    let height = preferred_height.min(area.height.saturating_sub(2)).max(1);
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::tui::{
        action::SidebarTab, components::props::OverlayProps, config::UiConfig, theme::UiTheme,
    };

    #[test]
    fn relay_menu_discloses_restart_policy_before_selection_even_when_the_list_scrolls() {
        for (transport_mode, scope, restart) in [
            (
                TransportMode::Saved(IrohPathMode::Auto),
                "Mode and relay edits save",
                "If saved, this repeats on restart.",
            ),
            (
                TransportMode::Temporary {
                    active: IrohPathMode::Auto,
                    saved: IrohPathMode::Auto,
                },
                "Temporary mode",
                "No announcement on normal restart.",
            ),
            (
                TransportMode::Temporary {
                    active: IrohPathMode::Auto,
                    saved: IrohPathMode::DirectOnly,
                },
                "Temporary mode",
                "Saved mode repeats this on restart.",
            ),
        ] {
            for (width, height) in [(120, 30), (40, 12), (32, 10)] {
                let overlay = Overlay::Context(ContextMenu {
                    device_label: None,
                    revision: Default::default(),
                    actions: vec![
                        (
                            MenuAction::SetTransportMode(IrohPathMode::Auto),
                            "Auto",
                            false,
                        ),
                        (
                            MenuAction::SetTransportMode(IrohPathMode::RelayOnly),
                            "Relay only",
                            true,
                        ),
                        (
                            MenuAction::SetTransportMode(IrohPathMode::DirectOnly),
                            "Direct only",
                            true,
                        ),
                        (MenuAction::AddRelay, "Add relay", true),
                        (MenuAction::ToggleRelay(0), "Disable relay", true),
                        (MenuAction::RemoveRelay(0), "Remove relay", false),
                    ],
                    selected: 2,
                });
                let text = render_overlay_text(
                    OverlayProps {
                        contact: None,
                        focus: Panel::List,
                        sidebar_tab: SidebarTab::Relays,
                        transport_mode,
                        overlay: Some(&overlay),
                    },
                    width,
                    height,
                );
                let words = text
                    .replace('│', " ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                for phrase in [
                    scope,
                    "LAN multicast",
                    "public peer ID, local addresses and UDP port",
                    "disables chat relays",
                    "beyond the LAN",
                    restart,
                ] {
                    assert!(words.contains(phrase), "missing {phrase} in {text}");
                }
                assert!(text.contains("Direct only "), "{text}");
            }
        }
    }

    #[test]
    fn settings_error_scrolls_to_the_last_recovery_instruction() {
        let mut error = SettingsError {
            message: format!(
                "Could not restore settings. {} Restart required.",
                "Directory sync failed. ".repeat(20)
            ),
            scroll: 0,
        };
        for (width, height) in [(40, 12), (120, 30)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for scroll in [0, 100] {
                error.scroll = scroll;
                let mut actual = 0;
                terminal
                    .draw(|frame| {
                        actual = render_settings_error(
                            frame,
                            frame.area(),
                            &error,
                            &UiConfig::default().overlay,
                            &UiTheme::default(),
                        );
                    })
                    .unwrap();
                let text = buffer_to_string(terminal.backend().buffer());
                assert!(text.contains("Esc Close"));
                if scroll == 0 {
                    assert!(text.contains("Could not restore settings."));
                } else {
                    assert!(actual < scroll);
                    assert!(text.contains("required."), "{text}");
                }
            }
        }
    }

    #[test]
    fn context_menu_keeps_lan_discovery_and_current_mode_visible() {
        let overlay = Overlay::Context(ContextMenu {
            device_label: None,
            revision: Default::default(),
            actions: vec![(
                MenuAction::SetTransportMode(IrohPathMode::DirectOnly),
                transport_menu_label(IrohPathMode::DirectOnly),
                false,
            )],
            selected: 0,
        });
        let text = render_overlay_text(
            OverlayProps {
                contact: None,
                focus: Panel::List,
                sidebar_tab: SidebarTab::Relays,
                transport_mode: TransportMode::Saved(IrohPathMode::DirectOnly),
                overlay: Some(&overlay),
            },
            48,
            16,
        );
        assert!(
            text.contains("Direct only (current mode)") && text.contains("LAN multicast"),
            "{text}"
        );
    }

    #[test]
    fn confirm_modal_highlights_only_the_selected_choice() {
        let theme = UiTheme::default();
        let contact = crate::tui::tests::contact(21);
        let id = contact.id();

        let cancel_selected = Overlay::Confirm {
            action: MenuAction::RemoveContact(id),
            confirm_selected: false,
        };
        let cancel_styles = choice_styles(&render_overlay_buffer(
            OverlayProps {
                contact: Some(&contact),
                focus: Panel::List,
                sidebar_tab: SidebarTab::Contacts,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                overlay: Some(&cancel_selected),
            },
            80,
            24,
        ));
        assert_eq!(
            cancel_styles
                .map(|(confirm, cancel)| ((confirm.fg, confirm.bg), (cancel.fg, cancel.bg))),
            Some((
                (Some(theme.muted), Some(theme.panel)),
                (Some(theme.text), Some(theme.blue))
            )),
            "Cancel should be highlighted while Confirm stays muted"
        );

        let confirm_selected = Overlay::Confirm {
            action: MenuAction::RemoveContact(id),
            confirm_selected: true,
        };
        let confirm_styles = choice_styles(&render_overlay_buffer(
            OverlayProps {
                contact: Some(&contact),
                focus: Panel::List,
                sidebar_tab: SidebarTab::Contacts,
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                overlay: Some(&confirm_selected),
            },
            80,
            24,
        ));
        assert_eq!(
            confirm_styles
                .map(|(confirm, cancel)| ((confirm.fg, confirm.bg), (cancel.fg, cancel.bg))),
            Some((
                (Some(theme.danger), Some(theme.blue)),
                (Some(theme.muted), Some(theme.panel))
            )),
            "Confirm should be highlighted while Cancel stays muted"
        );
    }

    fn render_overlay_text(props: OverlayProps<'_>, width: u16, height: u16) -> String {
        buffer_to_string(&render_overlay_buffer(props, width, height))
    }

    fn render_overlay_buffer(
        props: OverlayProps<'_>,
        width: u16,
        height: u16,
    ) -> ratatui::buffer::Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                render_overlay(
                    frame,
                    frame.area(),
                    props,
                    &UiConfig::default().overlay,
                    &UiTheme::default(),
                )
            })
            .expect("draw");
        terminal.backend().buffer().clone()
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

    fn choice_styles(
        buffer: &ratatui::buffer::Buffer,
    ) -> Option<(ratatui::style::Style, ratatui::style::Style)> {
        let width = buffer.area.width;
        let height = buffer.area.height;
        for y in 0..height {
            let mut row = String::new();
            for x in 0..width {
                row.push_str(buffer[(x, y)].symbol());
            }
            let Some(confirm_at) = row.find("Confirm") else {
                continue;
            };
            let Some(cancel_at) = row.find("Cancel") else {
                continue;
            };
            return Some((
                buffer[(confirm_at as u16, y)].style(),
                buffer[(cancel_at as u16, y)].style(),
            ));
        }
        None
    }
}
