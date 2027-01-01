//! Settings review contains the exact action and a safe network origin.
//! A confirmation is enabled only after all pages of that review were drawn.
use super::{
    form::{Document, Viewport},
    relay_policy::{HOME_RELAYS, mode_notice},
    state::settings::{Network, Page, SettingsState},
};
use crate::{
    domain::{
        nostr::{NostrEdit, NostrPolicy},
        relay::{IrohEdit, RelaySource},
    },
    tui::{config::OverlayConfig, model::TransportMode, theme::UiTheme},
};
use ratatui::{Frame, layout::Rect, style::Style};

pub(crate) struct SettingsProps<'a> {
    pub state: &'a SettingsState,
    pub nostr: &'a NostrPolicy,
    pub mode: TransportMode,
}

pub(crate) fn render_settings(
    frame: &mut Frame,
    area: Rect,
    props: SettingsProps<'_>,
    config: &OverlayConfig,
    theme: &UiTheme,
) -> Viewport {
    let SettingsProps { state, nostr, mode } = props;
    let title = match &state.page {
        Page::Discovery if state.saved => " Nostr discovery · Saved ",
        Page::Discovery => " Nostr discovery ",
        Page::Entry(Network::Nostr, _) => " Add Nostr relay ",
        Page::Entry(Network::Iroh, _) => " Add Iroh relay ",
        Page::Invalid(Network::Nostr, _) => " Nostr URL rejected ",
        Page::Invalid(Network::Iroh, _) => " Iroh URL rejected ",
        Page::Nostr(..) => " Review Nostr settings ",
        Page::Iroh(..) | Page::Mode(_) => " Review Iroh chat ",
    };
    let mut doc = Document::open(frame, area, title, config, theme);
    let normal = Style::new().fg(theme.text);
    let warning = Style::new().fg(theme.amber);
    let muted = Style::new().fg(theme.muted);
    let mut selection = None;
    let help = match &state.page {
        Page::Discovery => {
            doc.push("Preferences only · Tab selects a row", normal);
            if !nostr.rows().iter().any(|row| row.search) {
                doc.push(
                    "No search relays. Press a to add a row if needed, then s to enable Search.",
                    warning,
                );
            }
            for (index, row) in nostr.rows().iter().enumerate() {
                let source = match row.source {
                    RelaySource::User => "user",
                    RelaySource::BuiltIn => "built-in",
                };
                let selected = index == state.selected;
                let mark = |on| if on { "x" } else { " " };
                let start = doc.lines.len();
                doc.push(
                    &format!(
                        "#{} {source} [{}] Search [{}] Publish",
                        index + 1,
                        mark(row.search),
                        mark(row.publish)
                    ),
                    if selected {
                        normal.bg(theme.blue).bold()
                    } else {
                        normal
                    },
                );
                // Keep the flag row and the first line of its destination
                // together. The separate review includes the complete URL.
                if selected {
                    selection = Some((start, doc.lines.len() + 1));
                }
                doc.push(row.relay().as_str(), muted);
            }
            doc.push(
                "Only user rows can be removed. PgUp/Dn to read. Esc returns to Iroh.",
                muted,
            );
            Some("a Add Esc")
        }
        Page::Entry(network, editor) => {
            doc.push(
                match network {
                    Network::Iroh => {
                        "Public HTTP(S) or WebSocket URL. Paths stay hidden but are saved."
                    }
                    Network::Nostr => "Root wss:// URL or ws:// loopback IP. No routed paths.",
                },
                normal,
            );
            doc.push("No credentials, queries or fragments.", warning);
            doc.push(
                &format!(
                    "Hidden input · {} characters",
                    editor.text().chars().count()
                ),
                normal,
            );
            Some("Enter Review   Esc Cancel")
        }
        Page::Invalid(_, message) => {
            doc.push(message, warning);
            Some("Esc Close")
        }
        Page::Mode(next) => {
            doc.push(
                &format!("Change mode to {}", next.display_label()),
                normal.bold(),
            );
            doc.push(HOME_RELAYS, normal);
            doc.push(&mode_notice(mode), warning);
            None
        }
        Page::Iroh(edit, origin) => {
            let action = match edit {
                IrohEdit::Add(_) => "Add enabled relay · path hidden".into(),
                IrohEdit::Enable { index, enabled } => format!(
                    "{} relay #{}",
                    if *enabled { "Enable" } else { "Disable" },
                    index + 1
                ),
                IrohEdit::Remove { index } => format!("Remove relay #{}", index + 1),
            };
            doc.push(&action, normal.bold());
            doc.push(origin, normal);
            doc.push(HOME_RELAYS, normal);
            doc.push("Saving rebuilds chat transport.", warning);
            None
        }
        Page::Nostr(edit, origin) => {
            let verb = |enabled| if enabled { "Enable" } else { "Disable" };
            let action = match edit {
                NostrEdit::Add(_) => "Add relay · Search off · Publish off".into(),
                NostrEdit::Search { index, enabled } => {
                    format!("{} Search for #{}", verb(*enabled), index + 1)
                }
                NostrEdit::Publish { index, enabled } => {
                    format!("{} Publish eligibility for #{}", verb(*enabled), index + 1)
                }
                NostrEdit::Remove { index } => format!("Remove relay #{}", index + 1),
            };
            doc.push(&action, normal.bold());
            doc.push(origin, normal);
            if matches!(
                edit,
                NostrEdit::Search { enabled: false, .. } | NostrEdit::Remove { .. }
            ) {
                doc.push(
                    "Withdraw daily name checks here before saving. Resuming them requires fresh approval even if saving fails.",
                    warning,
                );
            }
            if matches!(
                edit,
                NostrEdit::Remove { .. } | NostrEdit::Publish { enabled: false, .. }
            ) {
                doc.push(
                    "Withdraw any publication approval and stop retries here before saving. Even if saving fails, withdrawn consent requires fresh approval.",
                    warning,
                );
            }
            doc.push(
                "Search exposes your IP and the queried public key to the operator. Publishing needs separate primary approval. Remote copies can remain. Sharing hints is independent.",
                normal,
            );
            None
        }
    };
    if matches!(state.page, Page::Mode(_) | Page::Iroh(..)) {
        doc.push(&format!("Active · {}", mode.active().as_str()), normal);
        match mode {
            TransportMode::Temporary { saved,.. } => doc.push(
                &format!(
                    "RATHOLE_IROH_PATH_MODE launch override. Mode changes are temporary. Restart without it uses saved {}. Relay edits persist.",
                    saved.as_str()
                ),
                warning,
            ),
            TransportMode::Saved(saved) => doc.push(
                &format!("Saved · {}. Changes persist on restart.", saved.as_str()), normal,
            ),
            TransportMode::Blocked(_) => unreachable!("blocked editor"),
        }
    }
    let view = doc.viewport(
        state.viewport,
        state.scroll,
        help.is_none(),
        selection,
        false,
    );
    let hint = if matches!(state.page, Page::Discovery) && view.enabled {
        if state.can_remove(nostr) {
            "a Add s Search p Publish r Remove Esc"
        } else {
            "a Add s Search p Publish Esc"
        }
    } else if let Some(hint) = help {
        hint
    } else if view.enabled {
        "y Apply   Esc Cancel"
    } else {
        "PgDn Read more   Esc Cancel"
    };
    doc.draw(frame, view, hint, theme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{network::chat::IrohPathMode, tui::config::UiConfig};
    use ratatui::{Terminal, backend::TestBackend};

    fn draw(state: &SettingsState, width: u16, height: u16) -> (String, Viewport) {
        let config = UiConfig::default();
        let policy = NostrPolicy::shipped();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut viewport = None;
        terminal
            .draw(|frame| {
                viewport = Some(render_settings(
                    frame,
                    frame.area(),
                    SettingsProps {
                        state,
                        nostr: &policy,
                        mode: TransportMode::Temporary {
                            active: IrohPathMode::Auto,
                            saved: IrohPathMode::RelayOnly,
                        },
                    },
                    &config.overlay,
                    &config.theme,
                ));
            })
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .replace(['│', ' '], "");
        (text, viewport.unwrap())
    }

    #[test]
    fn disclosure_precedes_every_confirmation_and_reflows_at_minimum_width() {
        for (page, terms) in [
            (
                Page::Nostr(
                    NostrEdit::Remove { index: 0 },
                    "wss://user.example.org/".into(),
                ),
                vec![
                    "Withdrawdailynamechecks",
                    "Withdrawanypublicationapproval",
                    "freshapproval",
                ],
            ),
            (
                Page::Mode(IrohPathMode::DirectOnly),
                vec![
                    "homerelay",
                    "LANmulticast",
                    "RATHOLE_IROH_PATH_MODE",
                    "Active·auto",
                    "savedrelay-only",
                ],
            ),
            (
                Page::Nostr(
                    NostrEdit::Publish {
                        index: 0,
                        enabled: false,
                    },
                    "wss://relay.primal.net/".into(),
                ),
                vec![
                    "Withdraw",
                    "freshapproval",
                    "queriedpublickey",
                    "primaryapproval",
                    "Remotecopies",
                    "Sharinghints",
                ],
            ),
        ] {
            let mut state = SettingsState::new(Default::default(), page, 0);
            let (wide, view) = draw(&state, 120, 28);
            for term in terms {
                assert!(wide.contains(term), "{term} missing in {wide}");
            }
            assert!(view.enabled && wide.contains("yApply"));
            state.viewport = Some(view);
            let (narrow, view) = draw(&state, 40, 12);
            assert!(!view.enabled && !narrow.contains("yApply"));
            state.viewport = Some(view);
            state.scroll = Some(view.advance(1, true));
            let (last, view) = draw(&state, 40, 12);
            assert!(view.enabled && last.contains("yApply"), "{last}");
        }
    }
}
