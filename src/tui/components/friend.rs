//! Friend discovery exposes only parsed public names and identifiers. Unparsed
//! input never enters the terminal buffer, even for one frame.
use super::{
    form::{Document, Viewport, date},
    profile::PUBLISH_PROFILE,
    state::friend::{Control, FriendState, Page, ResultContext},
};
use crate::{
    domain::{
        connection::ContactConnectionState,
        contact::{ApprovalAction, Permission},
        friend::LookupMode,
        nostr::MAX_RELAYS,
        profile::PublicIdFormat,
    },
    tui::{config::OverlayConfig, model::ContactView, theme::UiTheme},
};
use ratatui::{Frame, layout::Rect, style::Style};

const DIRECT_LOOKUP: &str =
    "Ask for a trusted Nostr ID or NIP-05 address. Press Esc, then f to enter it in Add friend.";
const DEVICES_REQUIRED: &str = "A public profile alone cannot enable chat.";

pub(crate) struct FriendProps<'a> {
    pub state: &'a FriendState,
    pub contact: Option<&'a ContactView>,
}

pub(crate) fn render_friend(
    frame: &mut Frame,
    area: Rect,
    props: FriendProps<'_>,
    config: &OverlayConfig,
    theme: &UiTheme,
) -> Viewport {
    let FriendProps { state, contact } = props;
    let title = match &state.page {
        Page::Input(_) => " Add friend ",
        Page::Details(_) => " Friend details ",
        Page::Alias(..) => " Edit alias ",
        Page::Preparing | Page::PreparingCandidate(_) => " Preparing search ",
        Page::Indexes { .. } => " Search by public name ",
        Page::Candidates(..) => " Name matches ",
        Page::PreparingName(_) => " Preparing name check ",
        Page::Destinations(dest, _) => match dest.mode {
            LookupMode::ProfileOnly => " Check name once ",
            LookupMode::Candidate => " Check selected account ",
            LookupMode::Direct(PublicIdFormat::Npub) => " Direct lookup · npub ",
            LookupMode::Direct(PublicIdFormat::Nprofile) => " Direct lookup · nprofile ",
            LookupMode::Address => " Verify NIP-05 address ",
        },
        Page::Searching(_) | Page::SearchingNames => " Searching ",
        Page::Review { preview, .. } => match preview.action {
            ApprovalAction::Add => " Review friend · Add ",
            ApprovalAction::Link(_) => " Review friend · Link ",
            ApprovalAction::Update(_) => " Review friend · Update ",
            ApprovalAction::AlreadyAdded(_) => " Review friend · Bind address ",
        },
        Page::Committing => " Applying decision ",
        Page::Result(..) => " Friend result ",
    };
    let mut doc = Document::open(frame, area, title, config, theme);
    let normal = Style::new().fg(theme.text);
    let warning = Style::new().fg(theme.amber);
    let muted = Style::new().fg(theme.muted);
    let mut selection = None;
    let mut option = |doc: &mut Document, index: usize, label: &str| {
        if index == state.selected {
            let start = doc.lines.len();
            doc.push(label, normal.bg(theme.blue).bold());
            selection = Some((start, doc.lines.len()));
        } else {
            doc.push(label, normal);
        }
    };
    let mut allowed = true;
    let restoring = contact.is_none() && state.page.restores_inactive_contact();
    let missing = state.target().is_some() && contact.is_none() && !restoring;
    let hint = match &state.page {
        _ if missing && !matches!(state.page, Page::Result(..)) => {
            doc.push("Contact changed. Start again.", warning);
            allowed = false;
            "Esc Close"
        }
        Page::Input(editor) => {
            doc.push(
                "Enter a public name, npub, nprofile or NIP-05 address",
                normal.bold(),
            );
            doc.push("Use a trusted source. Never enter private keys.", warning);
            doc.push(
                &format!(
                    "Hidden input · {} characters",
                    editor.text().chars().count()
                ),
                normal,
            );
            doc.push("Preview destinations offline.", muted);
            "Enter Preview   Esc Cancel"
        }
        Page::Details(_) => {
            let row = contact.expect("available contact");
            doc.push(
                &format!("#{} · {}", row.id().get(), row.compact_label()),
                normal.bold(),
            );
            if let Some(account) = row.account_id {
                doc.push(&account.npub(), normal);
                if let Some(name) = &row.public_name {
                    doc.push(&format!("Public name · {:?}", name.as_str()), normal);
                }
                if let Some(status) = row.name_check_status() {
                    doc.push(&format!("Name check · {status}"), normal);
                }
                if let Some(next) = row.refresh.and_then(|check| check.next) {
                    doc.push(&format!("Next eligible · {}", date(next.as_secs())), muted);
                }
                doc.push(&format!("NIP-05 · {}", row.address_status()), normal);
            } else {
                doc.push("Device only", muted);
            }
            let status = match row.connection_state() {
                ContactConnectionState::Connected => "Connected (local handshake)",
                ContactConnectionState::Connecting => "Connecting",
                ContactConnectionState::NotConnected => "Not connected",
            };
            doc.push(&format!("Devices {} · {status}", row.devices.len()), normal);
            for (index, control) in Control::for_contact(row).iter().enumerate() {
                option(&mut doc, index, control.label());
            }
            doc.push("Use x in Contacts to remove all access.", muted);
            "Tab Move  Enter  PgUp/Dn  Esc Close"
        }
        Page::Alias(_, editor, notice) => {
            doc.push("Local alias · leave empty to clear", normal);
            doc.push(&editor.with_cursor(), normal.bold());
            if let Some(message) = notice {
                doc.push(message, warning);
                allowed = false;
            }
            "Enter Save   Esc Cancel"
        }
        Page::Preparing | Page::PreparingName(_) | Page::PreparingCandidate(_) => "Esc Cancel",
        Page::Indexes {
            query,
            choices,
            selected,
        } => {
            doc.push(
                &format!("Search text · {:?}", query.as_str()),
                normal.bold(),
            );
            doc.push("Selected operators see this text and your IP. Profiles only. No devices or contacts.", warning);
            doc.push("Press a number to allow one search, including DNS.", muted);
            for (index, relay) in choices.iter().enumerate() {
                let mark = if selected.contains(relay) { "x" } else { " " };
                let source = if relay.is_hint() {
                    "Optional index"
                } else {
                    "Configured"
                };
                doc.push(
                    &format!("{} [{mark}] {} · {source}", index + 1, relay.as_str()),
                    normal,
                );
            }
            allowed = (1..=MAX_RELAYS).contains(&selected.len());
            if allowed {
                "Enter Search   PgUp/Dn   Esc Cancel"
            } else {
                doc.push(&format!("Select 1 to {MAX_RELAYS} relays."), warning);
                "Number Select   PgUp/Dn   Esc Cancel"
            }
        }
        Page::Candidates(rows, sources) => {
            doc.push(
                "Anyone can use the same name. Check the full key with your friend.",
                warning,
            );
            doc.push("PgDn to read source results below.", muted);
            for (index, row) in rows.iter().enumerate() {
                option(&mut doc, index, &row.label);
            }
            for source in sources {
                doc.push(source, normal);
            }
            doc.push(DIRECT_LOOKUP, muted);
            "Tab Move  Enter Preview  PgUp/Dn  Esc"
        }
        Page::Destinations(dest, selected) => {
            if let Some(name) = &dest.name {
                doc.push(&format!("HTTPS · {name}"), normal.bold());
                doc.push(
                    "The address domain receives the local name and can see your IP.",
                    warning,
                );
            }
            if let Some(key) = dest.account {
                doc.push(&key.npub(), normal);
            }
            doc.push(
                "Relay operators see your IP and the public key being searched. No posting or approval.",
                warning,
            );
            let candidate = dest.mode == LookupMode::Candidate;
            if dest.mode == LookupMode::ProfileOnly {
                doc.push("One profile check only. No devices, address lookup or changes to daily permission.", normal);
            } else {
                doc.push(
                    "Look up public name and devices. Existing friends' names can update without device approval.",
                    normal,
                );
            }
            if candidate {
                doc.push("Profile and devices on search relays", normal.bold());
            } else if !dest.configured.is_empty() {
                doc.push("Configured search relays", normal.bold());
            }
            for relay in &dest.configured {
                doc.push(relay.as_str(), normal);
            }
            if !dest.hints.is_empty() {
                doc.push(
                    if candidate {
                        "Optional index · profile only. Press a number to share the key once, including DNS."
                    } else {
                        "Extra hints · press a number to allow once, including DNS"
                    },
                    muted,
                );
                for (i, hint) in dest.hints.iter().enumerate() {
                    let mark = if selected.contains(hint) { "x" } else { " " };
                    doc.push(
                        &format!("{} [{mark}] {}", i + 1, hint.relay().as_str()),
                        normal,
                    );
                }
                doc.push(
                    &format!("Extra relays selected · {}", selected.len()),
                    muted,
                );
            }
            let count = dest.configured.len() + selected.len();
            if candidate && dest.configured.is_empty() {
                doc.push(DEVICES_REQUIRED, warning);
                doc.push(
                    "Enable Search in Relays → Nostr for a relay with the Rathole device list.",
                    warning,
                );
                allowed = false;
                "PgUp/Dn Read   Esc Cancel"
            } else if count == 0 {
                doc.push(
                    if dest.hints.is_empty() {
                        "No relay selected. Enable Search in Relays."
                    } else {
                        "No relay selected. Enable search relays or choose a hint."
                    },
                    warning,
                );
                allowed = false;
                "PgUp/Dn Read   Esc Cancel"
            } else if count > MAX_RELAYS {
                doc.push(
                    &format!("Too many relays. Select up to {MAX_RELAYS}."),
                    warning,
                );
                allowed = false;
                "PgUp/Dn Read   Esc Cancel"
            } else if dest.mode == LookupMode::ProfileOnly {
                "Enter Check once   Esc Cancel"
            } else {
                "Enter Search   PgUp/Dn   Esc Cancel"
            }
        }
        Page::Searching(_) | Page::SearchingNames => {
            doc.push(
                "Searching… Return to chat with f and press f again for results.",
                normal,
            );
            "f Chat   Esc Cancel"
        }
        Page::Review {
            preview,
            confirmation,
            sources,
        } => {
            if let Some(name) = &preview.public_name {
                doc.push(&format!("Public name · {:?}", name.as_str()), normal);
            }
            if let Some(name) = &preview.name {
                doc.push(&format!("NIP-05 · Verified · {name}"), normal.bold());
            }
            doc.push(&preview.account.npub(), normal.bold());
            doc.push(
                &format!(
                    "Revision {} · Expires {}",
                    preview.revision,
                    date(preview.expires_at)
                ),
                normal,
            );
            if let Some(row) = contact {
                doc.push(
                    &format!(
                        "Existing contact #{} · {}",
                        row.id().get(),
                        row.compact_label()
                    ),
                    normal,
                );
            } else if restoring {
                doc.push(
                    "This contact was removed. Approval restores local access.",
                    warning,
                );
            }
            for device in &preview.devices {
                let role = if device.primary { "Primary" } else { "Linked" };
                let (permission, style) = match device.permission {
                    Permission::Keep => ("active · keep access", normal),
                    Permission::Gain => ("active · gain access", normal),
                    Permission::Restore => {
                        ("WARNING · active · restore locally removed access", warning)
                    }
                    Permission::Convert => ("active · replace device-only access", warning),
                    Permission::Lose => ("withdrawn · lose access", warning),
                    Permission::Withdrawn => ("withdrawn · no access", muted),
                };
                doc.push(&format!("{role} {} · {permission}", device.label), style);
            }
            for source in sources {
                doc.push(source, muted);
            }
            doc.push(
                "Sources can omit newer records. Access is local and one-way. Current grants remain until you approve changes or remove access.",
                warning,
            );
            let decision = match preview.action {
                ApprovalAction::Add => {
                    doc.push("Optional private alias later.", normal);
                    doc.push(
                        &format!(
                            "Select the new friend in Contacts, then d → {}",
                            Control::Edit.label()
                        ),
                        normal,
                    );
                    "y Add friend   Esc Cancel"
                }
                ApprovalAction::Link(_) => "y Link contact   Esc Cancel",
                ApprovalAction::Update(_) if restoring => "y Restore contact   Esc Cancel",
                ApprovalAction::Update(_) => "y Update devices   Esc Cancel",
                ApprovalAction::AlreadyAdded(_) => "y Bind address   Esc Cancel",
            };
            if confirmation.is_none() {
                doc.push(
                    "Compare the full npub with your friend through an independent channel. Only press v if it matches.",
                    warning,
                );
                "v I compared the key   Esc Cancel"
            } else {
                decision
            }
        }
        Page::Committing => "Waiting for confirmation",
        Page::Result(context, message, sources) => {
            doc.push(message, warning);
            if let Some(row) = contact {
                doc.push(&format!("Contact · {:?}", row.compact_label()), normal);
            } else if let Some(id) = state.target() {
                doc.push(&format!("Contact #{} no longer active", id.get()), muted);
            }
            match context {
                ResultContext::General | ResultContext::Contact(_) => {}
                ResultContext::NameSearch => doc.push(DIRECT_LOOKUP, normal),
                ResultContext::DeviceListUnavailable => {
                    doc.push(DEVICES_REQUIRED, normal);
                    doc.push(&format!("Owner · Profile → {PUBLISH_PROFILE} → Device list. Enable Search on the same relay in Relays → Nostr, then try again."), normal);
                }
            }
            for source in sources {
                doc.push(source, normal);
            }
            "PgUp/Dn Read   Esc Close"
        }
    };
    let mut viewport = doc.viewport(
        state.viewport,
        state.scroll,
        selection.is_none(),
        selection,
        false,
    );
    let hint = if !viewport.enabled
        && matches!(
            state.page,
            Page::Review { .. } | Page::Destinations(..) | Page::Indexes { .. }
        ) {
        "PgDn Read more   Esc Cancel"
    } else if !viewport.enabled && matches!(state.page, Page::Candidates(..)) {
        "Tab Move   PgUp/Dn Read   Esc Cancel"
    } else {
        hint
    };
    viewport.enabled &= allowed;
    doc.draw(frame, viewport, hint, theme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{
            contact::{ApprovalPreview, KeyConfirmation, ReviewedDevice},
            friend::FriendId,
        },
        tui::{
            config::UiConfig,
            tests::{account_id, contact},
        },
    };
    use ratatui::{Terminal, backend::TestBackend};

    fn draw(state: &FriendState, row: &ContactView, width: u16, height: u16) -> (String, Viewport) {
        let config = UiConfig::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut view = None;
        terminal
            .draw(|frame| {
                view = Some(render_friend(
                    frame,
                    frame.area(),
                    FriendProps {
                        state,
                        contact: Some(row),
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
        (text, view.unwrap())
    }

    #[test]
    fn exact_permissions_and_full_key_are_readable_before_and_after_reflow() {
        use Permission::*;
        let row = contact(2);
        let devices = [Keep, Gain, Restore, Convert, Lose, Withdrawn]
            .into_iter()
            .enumerate()
            .map(|(index, permission)| ReviewedDevice {
                label: format!("#{}", index + 1),
                primary: index == 0,
                permission,
            })
            .collect();
        let mut state = FriendState::new(
            FriendId(1),
            Page::Review {
                preview: ApprovalPreview {
                    action: ApprovalAction::Link(row.id()),
                    name: None,
                    public_name: Some(
                        crate::domain::contact::Alias::new("amy@example.org".into()).unwrap(),
                    ),
                    account: account_id(),
                    revision: 123,
                    expires_at: 2_000_000_000,
                    devices,
                },
                sources: vec!["Partial coverage".into()],
                confirmation: Some(KeyConfirmation::Pinned),
            },
        );
        let (wide, view) = draw(&state, &row, 120, 32);
        assert!(view.enabled && wide.contains("yLinkcontact"));
        assert!(wide.contains("Publicname·\"amy@example.org\""));
        assert!(!wide.contains("Verified"));
        for label in [
            &account_id().npub(),
            "Revision123",
            "Expires2033",
            "Existingcontact#2",
            "Primary#1·active·keepaccess",
            "Linked#2·active·gainaccess",
            "Linked#3·WARNING·active·restorelocallyremovedaccess",
            "Linked#4·active·replacedevice-onlyaccess",
            "Linked#5·withdrawn·loseaccess",
            "Linked#6·withdrawn·noaccess",
            "Partialcoverage",
        ] {
            assert!(wide.contains(label), "{label} absent in {wide}");
        }
        assert!(!wide.contains(crate::tui::tests::ENDPOINT));
        state.viewport = Some(view);
        let (top, first) = draw(&state, &row, 40, 12);
        assert!(!first.enabled && top.contains(&account_id().npub()) && !top.contains("yLink"));
        state.viewport = Some(first);
        state.scroll = Some(first.advance(1, true));
        let (_, middle) = draw(&state, &row, 40, 12);
        state.viewport = Some(middle);
        state.scroll = Some(middle.advance(1, true));
        let (bottom, last) = draw(&state, &row, 40, 12);
        assert!(last.enabled && bottom.contains("yLinkcontact"));
        state.viewport = Some(last);
        let (_, resized) = draw(&state, &row, 45, 13);
        assert_eq!(resized.offset, 0);
        assert!(!resized.enabled);
    }
}
