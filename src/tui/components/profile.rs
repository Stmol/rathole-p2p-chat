//! Profile replaces the whole frame so unrelated conversation, endpoint and
//! clipboard data cannot show through. A review advances by visible rows only.
mod publication;

use super::{
    form::{Document, Viewport},
    state::profile::{Control, Notice, Page, ProfileState},
};
use crate::{
    domain::account_profile::{ProfileIntent, ProfileRole, ProfileView, Retry},
    tui::{config::OverlayConfig, theme::UiTheme},
};
use publication::label;
use ratatui::{Frame, layout::Rect, style::Style};

pub(super) const PUBLISH_PROFILE: &str = "Publish profile";

pub(crate) struct ProfileProps<'a> {
    pub view: &'a ProfileView,
    pub state: &'a ProfileState,
}

pub(crate) fn render_profile(
    frame: &mut Frame,
    area: Rect,
    props: ProfileProps<'_>,
    config: &OverlayConfig,
    theme: &UiTheme,
) -> Viewport {
    let ProfileProps { view, state } = props;
    let title = match state.page {
        Page::Home => " Profile ",
        Page::UnsafeName => " Name entry blocked ",
        Page::Name { welcome: true, .. } => " Welcome to Rathole ",
        Page::Name { .. } => " Edit local name ",
        Page::Share(_) => " Share profile ",
        Page::Daily(_) => " Daily name checks ",
        Page::DailyReview(..) => " Review daily name checks ",
        Page::StopDaily => " Stop daily name checks ",
        Page::Publish(_) => " Publish profile ",
        Page::Sources(_) => " Check existing profile ",
        Page::ShareReview(..) => " Review sharing ",
        Page::PublishReview(..) => " Review publication ",
        Page::Stop(_) => " Stop publication ",
    };
    let mut doc = Document::open(frame, area, title, config, theme);
    let normal = Style::new().fg(theme.text);
    let warning = Style::new().fg(theme.amber);
    let muted = Style::new().fg(theme.muted);
    let controls = state.controls(view);
    let role = if view.role == ProfileRole::Primary {
        "Primary"
    } else {
        "Linked"
    };
    match &state.page {
        Page::UnsafeName => {
            doc.push("Invalid or unsafe name", warning);
            doc.push("Possible secret detected. Input discarded. Close and reopen Profile to start over.",normal);
        }
        Page::Home => {
            let name = view
                .name
                .as_ref()
                .map_or("Name unset", |name| name.as_str());
            doc.push(&format!("{role} device · Local · {name}"), normal.bold());
            doc.push(&view.account.npub(), normal);
        }
        Page::Name { .. } => {
            doc.push("Display name · only on this device", normal.bold());
            if controls.contains(&Control::Publish) {
                doc.push(&format!("{PUBLISH_PROFILE} saves locally first."), muted);
                doc.push("Public drafts need separate approval.", muted);
            } else if view.role == ProfileRole::Primary {
                doc.push(
                    &format!("Approve a separate public draft in\nProfile → {PUBLISH_PROFILE}."),
                    muted,
                );
            }
        }
        Page::Share(_) => {
            doc.push(&view.account.npub(), normal);
            doc.push(
                "Public relay hints are optional.\nReview checks DNS before copying.",
                muted,
            );
            if view.hints.is_empty() {
                doc.push("No public hints configured.", warning);
            }
        }
        Page::Daily(_) => {
            doc.push(
                "Choose search relays for daily friend name checks on this device.",
                normal,
            );
            doc.push(
                "Only the reviewed selection will receive automatic queries.",
                muted,
            );
        }
        Page::DailyReview(_, relays) => {
            doc.push("Each operator learns your IP and the\npublic keys of all current and future active account friends.", warning);
            for relay in relays {
                doc.push(relay.as_str(), normal.bold());
            }
            doc.push("First check due immediately. Repeat every 24 hours.\nChecks run during chat and resume after restart.", normal);
            doc.push(
                "Retry after 1 hour on the first failure, then every 24 hours.",
                normal,
            );
            doc.push(
                "Approving replaces the previous selection.\nChecks never publish or change access.",
                muted,
            );
        }
        Page::StopDaily => {
            doc.push(
                "Stop checks and clear schedules for all friends on this device?",
                warning,
            );
            for relay in &view.refresh_relays {
                doc.push(relay.as_str(), normal);
            }
            doc.push(
                "Saved names and permissions stay. Operators may retain previous queries.",
                normal,
            );
        }
        Page::Publish(draft) => {
            if view.targets.is_empty() {
                doc.push("No eligible publication relays.", warning);
            } else {
                doc.push("Only final approval publishes.", normal);
            }
            if draft.name.is_none() && draft.devices.is_none() {
                publication::routes(&mut doc, normal, muted);
            }
            if draft.name.is_some() {
                doc.push("Editing this draft keeps your local name unchanged.", muted);
            }
            if draft.devices.is_some() {
                doc.push(
                    "Preparing a newer list cancels old device retries even if you leave review.",
                    warning,
                );
            }
        }
        Page::Sources(choice) => {
            doc.push(
                "These operators will see your IP and public key when checking the latest profile.",
                warning,
            );
            doc.push(&view.account.npub(), normal);
            for relay in choice.sources(&view.sources) {
                doc.push(relay.as_str(), normal);
            }
            doc.push(
                "This check publishes nothing. Review the result before sending.",
                muted,
            );
        }
        Page::ShareReview(_, profile) => {
            doc.push("Copy nprofile with these public hints?", warning);
            doc.push(&profile.account().npub(), normal);
            for hint in profile.hints() {
                doc.push(hint.relay().as_str(), normal);
            }
        }
        Page::PublishReview(_, preview) => publication::review(&mut doc, preview, normal, warning),
        Page::Stop(kind) => {
            doc.push(
                &format!("{} · Stop pending sends and retries?", label(*kind)),
                warning,
            );
            doc.push(
                "Remote copies can remain. Search and contact permissions are unchanged.",
                normal,
            );
        }
    }
    if matches!(state.page, Page::Home | Page::Name { welcome: true, .. }) {
        if view.role == ProfileRole::Linked {
            doc.push(
                "Only the primary controls publication. Its status is unknown here.",
                warning,
            );
        } else {
            publication::summary(&mut doc, view, warning, muted);
        }
        if let Some(reason) = view.publication_pause {
            doc.push(reason, warning);
        }
    }
    let mut selection = None;
    for (index, control) in controls.iter().copied().enumerate() {
        let selected = state.selected == index;
        let label = control_label(control, state, view);
        let style = if selected {
            normal.bg(theme.blue).bold()
        } else {
            normal
        };
        let start = doc.lines.len();
        doc.push(
            &format!("{} {label}", if selected { "›" } else { " " }),
            style,
        );
        if selected {
            selection = Some((start, doc.lines.len()));
        }
    }
    if matches!(state.page, Page::Home) && view.role == ProfileRole::Primary {
        publication::details(&mut doc, view, normal, muted);
    }
    if matches!(state.page, Page::Publish(_)) {
        doc.push("Skip name search. Share your Nostr ID.", normal);
        doc.push(publication::RECEIPTS, muted);
    }
    if matches!(state.page, Page::Home) {
        if let Some(reason) = view.refresh_pause {
            doc.push(reason, warning);
        } else if view.refresh_relays.is_empty() {
            doc.push("Daily name checks · Off", muted);
            if view.sources.is_empty() {
                doc.push("Enable Search in Relays to choose daily checks.", muted);
            }
        } else {
            doc.push("Daily name checks · On", normal);
        }
        for relay in &view.refresh_relays {
            doc.push(relay.as_str(), muted);
        }
    }
    if let Some(Notice::Message(message) | Notice::PreparationFailed(message)) = state.notice
        && view.publication_pause != Some(message)
        && view.refresh_pause != Some(message)
    {
        doc.push(message, warning);
    }
    if matches!(state.notice, Some(Notice::PreparationFailed(_)))
        && controls.contains(&Control::Publish)
    {
        doc.push("No new approval. Choose items again", warning);
        doc.push(&format!("in {PUBLISH_PROFILE} for a new review."), warning);
    }
    if state.committing() {
        let progress = match state.pending {
            Some(ProfileIntent::ConfirmRefresh(..)) => "Saving daily name checks…",
            Some(ProfileIntent::StopRefresh(_)) => "Stopping daily name checks…",
            _ => "Stopping publication…",
        };
        doc.push(progress, muted);
    } else if state.pending.is_some() {
        doc.push("Working… Esc to leave", muted);
    }
    let mut view = doc.viewport(
        state.viewport,
        state.scroll,
        state.page.review(),
        selection,
        state.notice.is_some() || state.pending.is_some(),
    );
    view.enabled &= state.pending.is_none();
    let Viewport { max, enabled, .. } = view;
    let hint = if state.committing() {
        "Waiting for confirmation"
    } else if matches!(state.page, Page::UnsafeName) {
        "Esc Close"
    } else if state.pending.is_some() {
        "Esc Leave"
    } else if state.page.review() {
        if !enabled {
            "PgDn Read more   Esc Cancel"
        } else {
            match state.page {
                Page::ShareReview(..) => "y Copy nprofile   Esc Cancel",
                Page::Sources(_) => "y Check profile   Esc Cancel",
                Page::Stop(_) => "y Stop publication   Esc Cancel",
                Page::DailyReview(..) => "y Save daily checks   Esc Cancel",
                Page::StopDaily => "y Stop daily checks   Esc Cancel",
                _ => "y Publish   Esc Cancel",
            }
        }
    } else if matches!(state.page, Page::Name { welcome: true, .. }) {
        if controls.contains(&Control::Publish) {
            "Tab Choose  Enter Save  Esc Skip"
        } else {
            "Enter Save privately  Esc Skip"
        }
    } else if controls.is_empty() {
        if max > 0 {
            "PgUp/Dn Read  Esc Close"
        } else {
            "Esc Close"
        }
    } else if max > 0 {
        "Tab Move  Enter  PgUp/Dn  Esc Close"
    } else {
        "Tab Move  Enter Select  Esc Close"
    };
    doc.draw(frame, view, hint, theme)
}

fn control_label(control: Control, state: &ProfileState, view: &ProfileView) -> String {
    use Control::*;
    let mark = |checked| if checked { "[x]" } else { "[ ]" };
    match (control, &state.page) {
        (Edit, _) => "Edit name".into(),
        (Copy, Page::Share(_)) => "Copy bare npub".into(),
        (Copy, _) => "Copy Nostr ID".into(),
        (Share, _) => "Share profile".into(),
        (Daily, _) => "Choose daily name checks".into(),
        (StopDaily, _) => "Stop daily name checks".into(),
        (DailyRelay(index), Page::Daily(selected)) => {
            let relay = &view.sources[index];
            format!("{} {}", mark(selected.contains(relay)), relay.as_str())
        }
        (ReviewDaily, _) => "Review daily checks".into(),
        (Publish, _) => PUBLISH_PROFILE.into(),
        (Stop(kind), _) => format!("Stop publication · {}", label(kind)),
        (Save, Page::Name { editor, .. }) => {
            let value = if state.editing(view) {
                editor.with_cursor()
            } else {
                editor.text().to_owned()
            };
            format!("Save privately · {value}")
        }
        (Hint(index), Page::Share(hints)) => {
            let hint = &view.hints[index];
            format!("{} {}", mark(hints.contains(hint)), hint.relay().as_str())
        }
        (Toggle(kind), Page::Publish(draft)) => {
            format!("{} {}", mark(draft.targets(kind).is_some()), label(kind))
        }
        (DraftName, Page::Publish(draft)) => {
            let value = if state.editing(view) {
                draft.editor.with_cursor()
            } else {
                draft.editor.text().to_owned()
            };
            format!("Public draft · {value}")
        }
        (Target(kind, index), Page::Publish(draft)) => {
            let relay = &view.targets[index];
            let targets = draft.targets(kind).as_ref().expect("selected event");
            format!(
                "{} {} · {}",
                mark(targets.relays.contains(relay)),
                label(kind),
                relay.as_str()
            )
        }
        (ToggleRetry(kind), Page::Publish(draft)) => {
            let targets = draft.targets(kind).as_ref().expect("selected event");
            format!(
                "{} {} · Retry transient failures",
                mark(targets.retry != Retry::Once),
                label(kind)
            )
        }
        (ReviewShare, _) => "Review sharing".into(),
        (ReviewPublication, Page::Publish(draft)) if draft.name.is_some() => {
            "Review lookup destinations".into()
        }
        (ReviewPublication, _) => "Review publication".into(),
        _ => unreachable!("controls are derived from the current page"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{
            account_profile::{
                Coverage, Outcome, RelayStatus, Renewal, RequestId, ShareId, Status,
            },
            nostr::{Relay, RelayHint},
            profile::PublicProfile,
        },
        tui::{config::UiConfig, tests::profile},
    };
    use ratatui::{Terminal, backend::TestBackend};

    fn draw(
        view: &ProfileView,
        state: &ProfileState,
        width: u16,
        height: u16,
    ) -> (String, Viewport) {
        let config = UiConfig::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut viewport = None;
        terminal
            .draw(|frame| {
                viewport = Some(render_profile(
                    frame,
                    frame.area(),
                    ProfileProps { view, state },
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
            .collect::<String>();
        (text, viewport.unwrap())
    }

    #[test]
    fn exact_public_key_and_long_ordered_hints_survive_wrapping() {
        let view = profile();
        let hints = [
            RelayHint::parse("wss://public-relay-with-a-long-name.example.org/").unwrap(),
            RelayHint::parse("wss://second.example.org/").unwrap(),
        ];
        let public = PublicProfile::selected(view.account, &hints).unwrap();
        let state = ProfileState::new(Page::ShareReview(ShareId(RequestId(1)), public));
        for width in [40, 120] {
            let (text, frame) = draw(&view, &state, width, 18);
            let compact = text.replace(['│', ' '], "");
            assert!(compact.contains(&view.account.npub()), "{text}");
            assert!(
                compact.find(hints[0].relay().as_str()).unwrap()
                    < compact.find(hints[1].relay().as_str()).unwrap()
            );
            assert!(frame.enabled && text.contains("y Copy nprofile"));
        }
    }

    #[test]
    fn profile_reports_each_relay_and_distinguishes_due_from_expired() {
        let mut view = profile();
        let received = RelayStatus {
            relay: Relay::saved("wss://a.example.org").unwrap(),
            enabled: true,
            attempts: 1,
            outcome: Outcome::Accepted,
            due: None,
        };
        let retry = RelayStatus {
            relay: Relay::saved("wss://b.example.org").unwrap(),
            enabled: true,
            attempts: 1,
            outcome: Outcome::Unconfirmed,
            due: Some(nostr::types::Timestamp::from_secs(2_000_000_000)),
        };
        view.publication = Some(Status {
            event_id: "private event reference".into(),
            expires_at: 2_000_001_000,
            renewal: Renewal::Due,
            coverage: Coverage::Partial,
            targets: vec![received, retry],
        });
        let state = ProfileState::new(Page::Home);
        let (text, _) = draw(&view, &state, 90, 25);
        for expected in [
            "Partial",
            "Renewal due",
            "Publish profile",
            "Stop publication",
            "wss://a.example.org/",
            "Accepted",
            "wss://b.example.org/",
            "Unconfirmed",
            "Next retry",
        ] {
            assert!(text.contains(expected), "{expected} missing from {text}");
        }
        assert!(!text.contains("private event reference"));
        view.publication.as_mut().unwrap().renewal = Renewal::ClockBehind;
        let (text, _) = draw(&view, &state, 90, 25);
        assert!(text.contains("Correct the system clock") && text.contains("Stop publication"));
        view.failed_stops
            .insert(crate::domain::account_profile::Kind::Roster);
        let (text, _) = draw(&view, &state, 90, 25);
        assert!(text.contains("Stop not saved") && text.contains("Retry Stop"));
        view.failed_stops.clear();
        let status = view.publication.as_mut().unwrap();
        status.renewal = Renewal::Expired;
        status.targets[1].due = None;
        let (text, _) = draw(&view, &state, 90, 25);
        assert!(
            text.contains("Expired")
                && !text.contains("Renewal due")
                && !text.contains("Next retry")
        );
    }
}
