//! Profile replaces the whole frame so unrelated conversation, endpoint and
//! clipboard data cannot show through. A review advances by visible rows only.
use super::state::profile::{Control, Page, ProfileState, Viewport};
use crate::{
    domain::account_profile::{ProfileRole, ProfileView, Renewal, Retry, Status},
    tui::{
        config::OverlayConfig,
        theme::{UiTheme, panel_block_with_theme},
    },
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

pub(crate) struct ProfileProps<'a> {
    pub view: &'a ProfileView,
    pub state: &'a ProfileState,
}

struct Document {
    width: usize,
    lines: Vec<Line<'static>>,
}
impl Document {
    // Use the rendered cell width for both scrolling and consent. Dropping
    // whitespace or abbreviating a URL would change the reviewed value.
    fn push(&mut self, text: &str, style: Style) {
        for line in text.split('\n') {
            let span = Span::raw(line);
            let mut row = String::new();
            let mut width = 0;
            for glyph in span.styled_graphemes(style) {
                let cells = Span::raw(glyph.symbol).width();
                if width + cells > self.width {
                    self.lines
                        .push(Line::styled(std::mem::take(&mut row), style));
                    width = 0;
                }
                width += cells;
                row.push_str(glyph.symbol);
            }
            self.lines.push(Line::styled(row, style));
        }
    }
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
        Page::Publish { .. } => " Publish ",
        Page::ShareReview(..) => " Review sharing ",
        Page::PublishReview(..) => " Review publication ",
        Page::Stop => " Stop publication ",
    };
    let area = area.centered(
        Constraint::Length(config.identity_width),
        Constraint::Fill(1),
    );
    let block = panel_block_with_theme(theme, title, true);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [body, help] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let width = usize::from(body.width);
    let height = usize::from(body.height);
    let mut doc = Document {
        width,
        lines: Vec::new(),
    };
    let normal = Style::new().fg(theme.text);
    let warning = Style::new().fg(theme.amber);
    let muted = Style::new().fg(theme.muted);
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
            doc.push(&format!("{role} device · {name}"), normal.bold());
            doc.push(&view.account.npub(), normal);
        }
        Page::Name { .. } => {
            doc.push("Display name · local to this device", normal.bold());
            doc.push("Private, not searchable or verified.", muted);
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
        Page::Publish { .. } => {
            if view.targets.is_empty() {
                doc.push("No eligible publication relays.", warning);
            } else {
                doc.push(
                    "Preparing a newer roster cancels old retries even if you leave review.",
                    warning,
                );
                doc.push("Publishing links current and withdrawn device IDs to this account. Others can keep copies.", normal);
            }
        }
        Page::ShareReview(_, profile) => {
            doc.push("Copy nprofile with these public hints?", warning);
            doc.push(&profile.account().npub(), normal);
            for hint in profile.hints() {
                doc.push(hint.relay().as_str(), normal);
            }
        }
        Page::PublishReview(_, preview) => {
            doc.push(preview.disclosure, warning);
            doc.push(&preview.npub, normal);
            let counts = format!(
                "Active {} · Withdrawn {}",
                preview.active, preview.withdrawn
            );
            doc.push(&counts, normal);
            doc.push(&format!("Revision {}", preview.revision), normal);
            doc.push(&format!("Expires {}", date(preview.expires_at)), normal);
            for relay in &preview.relays {
                doc.push(relay.as_str(), normal);
            }
            doc.push(retry_text(preview.retry), warning);
        }
        Page::Stop => {
            doc.push("Cancel pending publication and retries?", warning);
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
        } else if let Some(status) = &view.publication {
            let summary = format!(
                "Publication · {:?} · {}",
                status.coverage,
                renewal(status.renewal)
            );
            doc.push(&summary, warning);
        } else {
            doc.push("Public discovery off", muted);
        }
    }
    let mut selection = None;
    for (index, control) in state.controls(view).into_iter().enumerate() {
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
    if matches!(state.page, Page::Home)
        && view.role == ProfileRole::Primary
        && let Some(status) = &view.publication
    {
        status_rows(&mut doc, status, normal, muted);
    }
    if let Some(message) = state.notice {
        doc.push(message, warning);
    }
    if state.stopping() {
        doc.push("Stopping publication…", muted);
    } else if state.pending.is_some() {
        doc.push("Working… Esc to leave", muted);
    }
    let max = doc.lines.len().saturating_sub(height);
    let resized = state
        .viewport
        .is_some_and(|last| last.width != width || last.height != height);
    let auto = if state.notice.is_some() || state.pending.is_some() {
        max
    } else {
        selection.map_or(0, |(start, end)| start.min(end.saturating_sub(height)))
    };
    let offset = if resized && state.page.review() {
        0
    } else {
        state.scroll.unwrap_or(auto).min(max)
    };
    let enabled = state.pending.is_none()
        && if state.page.review() {
            offset == max
        } else {
            selection.is_some_and(|(start, end)| start >= offset && end <= offset + height)
        };
    let hint = if state.stopping() {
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
                Page::Stop => "y Stop publication   Esc Cancel",
                _ => "y Publish   Esc Cancel",
            }
        }
    } else if matches!(state.page, Page::Name { welcome: true, .. }) {
        "Tab Choose  Enter Save  Esc Skip"
    } else if max > 0 {
        "Tab Move  Enter  PgUp/Dn  Esc Close"
    } else {
        "Tab Move  Enter Select  Esc Close"
    };
    frame.render_widget(
        Paragraph::new(doc.lines)
            .scroll((u16::try_from(offset).expect("bounded profile document"), 0)),
        body,
    );
    frame.render_widget(
        Paragraph::new(hint).style(Style::new().fg(theme.green)),
        help,
    );
    Viewport {
        width,
        height,
        offset,
        max,
        enabled,
    }
}

fn control_label(control: Control, state: &ProfileState, view: &ProfileView) -> String {
    use Control::*;
    let mark = |checked| if checked { "[x]" } else { "[ ]" };
    match (control, &state.page) {
        (Edit, _) => "Edit name".into(),
        (Copy, Page::Share(_)) => "Copy bare npub".into(),
        (Copy, _) => "Copy Nostr ID".into(),
        (Share, _) => "Share profile".into(),
        (Publish, _) if view.publication.is_some() => "Refresh publication".into(),
        (Publish, _) => "Publish".into(),
        (Stop, _) => "Stop publication".into(),
        (Save, Page::Name { editor, .. }) => {
            let mut value = editor.text().to_owned();
            let cursor = value
                .char_indices()
                .nth(editor.cursor())
                .map_or(value.len(), |(i, _)| i);
            if state.editing() {
                value.insert(cursor, '▏');
            }
            format!("Save name · {value}")
        }
        (SaveAndPublish, _) => "Save and review discovery".into(),
        (Hint(index), Page::Share(hints)) => {
            let hint = &view.hints[index];
            format!("{} {}", mark(hints.contains(hint)), hint.relay().as_str())
        }
        (Target(index), Page::Publish { targets, .. }) => {
            let relay = &view.targets[index];
            format!("{} {}", mark(targets.contains(relay)), relay.as_str())
        }
        (ToggleRetry, Page::Publish { retry, .. }) => {
            format!("{} Retry transient failures", mark(*retry != Retry::Once))
        }
        (ReviewShare, _) => "Review sharing".into(),
        (ReviewPublication, _) => "Review publication".into(),
        _ => unreachable!("controls are derived from the current page"),
    }
}

fn retry_text(retry: Retry) -> &'static str {
    match retry {
        Retry::Once => "One attempt per relay. No retries.",
        Retry::RetryTransient => {
            "Up to two transient retries after 5 and 30 seconds, including across restart."
        }
    }
}

fn renewal(value: Renewal) -> &'static str {
    match value {
        Renewal::Current => "Current",
        Renewal::Due => "Renewal due",
        Renewal::Expired => "Expired",
    }
}

fn date(seconds: u64) -> String {
    let Ok(value) = i64::try_from(seconds)
        .map_err(|_| ())
        .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).map_err(|_| ()))
    else {
        return format!("Unix {seconds}");
    };
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        value.date(),
        value.hour(),
        value.minute(),
        value.second()
    )
}

fn status_rows(doc: &mut Document, status: &Status, normal: Style, muted: Style) {
    doc.push(&format!("Expires {}", date(status.expires_at)), normal);
    doc.push(
        "Relay confirmations do not guarantee global visibility.",
        muted,
    );
    for row in &status.targets {
        doc.push(row.relay.as_str(), normal.bold());
        doc.push(
            &format!(
                "{:?} · Attempts {}{}",
                row.outcome,
                row.attempts,
                if row.enabled { "" } else { " · disabled" }
            ),
            normal,
        );
        if let Some(due) = row.due {
            doc.push(
                &format!(
                    "Next {} {}",
                    if row.attempts == 0 {
                        "attempt"
                    } else {
                        "retry"
                    },
                    date(due.as_secs())
                ),
                muted,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{
            account_profile::{Coverage, Outcome, RelayStatus, RequestId, ShareId},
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
            "Refresh publication",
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
