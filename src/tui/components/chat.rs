//! Chat transcript and message-composer renderer.
//!
//! The component renders only the supplied in-memory transcript and draft. It
//! keeps message-card geometry, sender rails, cursor visibility, and delivery
//! labels local to presentation; it does not send messages or mutate `TuiData`.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span, Text},
    widgets::{Block, Padding, Paragraph, Wrap},
};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::tui::{
    action::ChatMode,
    components::props::ChatProps,
    config::ChatConfig,
    model::{DeliveryState, MessageSender, MessageView},
    theme::{UiTheme, panel_block_with_theme},
};

/// Horizontal inset of message/composer cards from the panel edges.
const CARD_INSET: u16 = 1;
/// One-cell-wide heavy box-drawing glyph used by OpenCode-style rails.
const RAIL_GLYPH: &str = "┃";
const RAIL_WIDTH: u16 = 1;
/// Inner horizontal padding inside each message/composer surface.
const CARD_PAD_X: u16 = 2;
/// Inner vertical padding inside each card.
const CARD_PAD_Y: u16 = 1;
/// Render the selected contact's transcript and composer.
///
/// An absent contact shows an empty-state prompt. A present contact gets a
/// bottom-anchored transcript, a one-row spacer, and a fixed-height composer
/// whose cursor is controlled by the borrowed props.
pub fn render_chat(
    frame: &mut Frame,
    area: Rect,
    props: ChatProps<'_>,
    config: &ChatConfig,
    theme: &UiTheme,
) {
    let title = chat_title(&props, area.width);
    let block = panel_block_with_theme(theme, title, props.focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(Block::new().style(Style::new().bg(theme.panel)), inner);

    let Some(contact) = props.contact else {
        let content = padded_content_area(inner, config.content_padding_y).unwrap_or(inner);
        frame.render_widget(
            Paragraph::new("Select a contact to start a conversation")
                .style(Style::new().fg(theme.muted).bg(theme.panel)),
            content,
        );
        return;
    };

    let Some(content) = padded_content_area(inner, config.content_padding_y) else {
        return;
    };

    // Blank spacer row separates the transcript from the composer (messenger-style).
    let [transcript, _spacer, composer] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(config.composer_height),
    ])
    .areas(content);

    render_transcript(
        frame,
        transcript,
        &props,
        &contact.compact_label(),
        config,
        theme,
    );
    render_composer(frame, composer, &props, config, theme);
}

/// Approval warnings stay visible across typing and connection changes.
fn chat_title(props: &ChatProps<'_>, width: u16) -> Line<'static> {
    let Some(contact) = props.contact else {
        return Line::from(" Chat ");
    };
    let prefix = if contact.approval_required {
        " Approval needed · "
    } else {
        " "
    };
    let cells = usize::from(width).saturating_sub(Span::raw(prefix).width() + 3);
    let label = contact.fitted_label(cells);
    Line::from(format!("{prefix}{label} "))
}

/// Renders the newest messages that fit in the transcript rectangle.
fn render_transcript(
    frame: &mut Frame,
    area: Rect,
    props: &ChatProps<'_>,
    contact_name: &str,
    config: &ChatConfig,
    theme: &UiTheme,
) {
    let messages = props.messages;
    if messages.is_empty() {
        frame.render_widget(
            Paragraph::new("No messages yet").style(Style::new().fg(theme.muted).bg(theme.panel)),
            area,
        );
        return;
    }

    // scroll_offset = how far up from the newest message (0 = pinned to bottom).
    let from_bottom = props.scroll_offset.min(messages.len());
    let end = messages.len().saturating_sub(from_bottom);
    if end == 0 {
        return;
    }

    let Some(card_area) = card_rect(area) else {
        return;
    };
    let Some(surface_area) = card_surface_rect(card_area) else {
        return;
    };
    let width = surface_area.width;
    let mut start = end;
    let mut used_height = 0u16;
    while start > 0 {
        let message = &messages[start - 1];
        let author = match message.sender {
            MessageSender::Local => "You",
            MessageSender::Contact => contact_name,
        };
        let height = message_height(message, author, width, theme);
        let gap = if used_height == 0 {
            0
        } else {
            config.message_gap
        };
        if used_height > 0 && used_height.saturating_add(gap).saturating_add(height) > area.height {
            break;
        }
        used_height = used_height.saturating_add(gap).saturating_add(height);
        start -= 1;
        if used_height >= area.height {
            break;
        }
    }

    let visible = &messages[start..end];
    let bottom = area.y.saturating_add(area.height);
    let mut y = bottom.saturating_sub(used_height.min(area.height));

    for (index, message) in visible.iter().enumerate() {
        if y >= bottom {
            break;
        }
        let remaining = bottom.saturating_sub(y);
        let rail = match message.sender {
            MessageSender::Local => theme.blue,
            MessageSender::Contact => theme.muted,
        };
        let author = match message.sender {
            MessageSender::Local => "You",
            MessageSender::Contact => contact_name,
        };
        let height = message_height(message, author, width, theme).min(remaining);
        if height == 0 {
            break;
        }
        let rail_area = Rect::new(card_area.x, y, RAIL_WIDTH, height);
        let message_area = Rect::new(surface_area.x, y, surface_area.width, height);
        render_rail(frame, rail_area, rail);
        frame.render_widget(message_card(message, author, rail, theme), message_area);
        if message.delivery == Some(DeliveryState::UnknownContact) {
            // Reserve the bottom padding for the refusal, even when a tall
            // body clips the metadata and a sibling needs no approval.
            let [_, reason] =
                Layout::vertical([Constraint::Min(0), Constraint::Length(CARD_PAD_Y)])
                    .areas(message_area);
            frame.render_widget(
                Paragraph::new(APPROVAL_REFUSAL)
                    .centered()
                    .style(Style::new().fg(theme.danger).bg(theme.message)),
                reason,
            );
        }
        y = y.saturating_add(height);

        if index + 1 < visible.len() && y.saturating_add(config.message_gap) <= bottom {
            y = y.saturating_add(config.message_gap);
        }
    }
}

/// Renders the draft surface and focus-dependent cursor rail.
fn render_composer(
    frame: &mut Frame,
    area: Rect,
    props: &ChatProps<'_>,
    config: &ChatConfig,
    theme: &UiTheme,
) {
    let Some(card_area) = card_rect(area) else {
        return;
    };
    let Some(surface_area) = card_surface_rect(card_area) else {
        return;
    };
    let insert = props.focused && props.mode == ChatMode::Insert;
    let rail = if insert { theme.blue } else { theme.muted };
    let draft = props.draft;
    let content_width = usize::from(
        surface_area
            .width
            .saturating_sub(config.content_padding_x.saturating_mul(2)),
    );
    let body = composer_body(props, draft, content_width, insert, config, theme);
    let block = Block::new()
        .style(Style::new().bg(theme.message))
        .padding(Padding::new(
            config.content_padding_x,
            config.content_padding_x,
            1,
            1,
        ));
    let rail_area = Rect::new(card_area.x, card_area.y, RAIL_WIDTH, card_area.height);
    render_rail(frame, rail_area, rail);
    frame.render_widget(
        Paragraph::new(body)
            .style(Style::new().bg(theme.message))
            .block(block),
        surface_area,
    );
}

/// Builds the composer line for normal or insert mode without mutating the draft.
fn composer_body(
    props: &ChatProps<'_>,
    draft: &str,
    width: usize,
    insert: bool,
    config: &ChatConfig,
    theme: &UiTheme,
) -> Line<'static> {
    if !insert {
        let body = if draft.is_empty() {
            "Type a message…".to_owned()
        } else {
            draft_suffix(draft, width).to_owned()
        };
        let style = if draft.is_empty() {
            Style::new().fg(theme.muted)
        } else {
            Style::new().fg(theme.text)
        };
        return Line::from(Span::styled(body, style));
    }

    // Editing uses scalar offsets. Highlight the entire cluster containing that offset.
    let mut offset = props.cursor;
    let (start, cluster) = draft
        .grapheme_indices(true)
        .find(|(_, glyph)| {
            let count = glyph.chars().count();
            if offset < count {
                return true;
            }
            offset -= count;
            false
        })
        .unwrap_or((draft.len(), ""));
    let cursor_cell = if cluster.width() == 0 || cluster.width() > width {
        config.cursor_glyph
    } else {
        cluster
    };
    let available = width.saturating_sub(cursor_cell.width());
    let before = draft_suffix(&draft[..start], available);
    let after = draft[start + cluster.len()..].to_owned();
    let cursor_style = if props.cursor_visible {
        Style::new().fg(theme.message).bg(theme.blue)
    } else {
        Style::new().fg(theme.text)
    };
    Line::from(vec![
        Span::styled(before.to_owned(), Style::new().fg(theme.text)),
        Span::styled(cursor_cell.to_owned(), cursor_style),
        Span::styled(after, Style::new().fg(theme.text)),
    ])
}

/// Builds one message card with sender, timestamp, and delivery metadata.
fn message_card<'a>(
    message: &'a MessageView,
    author: &str,
    rail: ratatui::style::Color,
    theme: &UiTheme,
) -> Paragraph<'a> {
    let block = Block::new()
        .style(Style::new().fg(theme.text).bg(theme.message))
        .padding(card_padding());
    Paragraph::new(Text::from(vec![
        Line::from(message.body.as_str()),
        Line::from(message_meta_spans(message, author, rail, theme)),
    ]))
    .style(Style::new().fg(theme.text).bg(theme.message))
    .wrap(Wrap { trim: false })
    .block(block)
}

/// Builds the metadata line while omitting delivery labels for incoming messages.
fn message_meta_spans(
    message: &MessageView,
    author: &str,
    rail: ratatui::style::Color,
    theme: &UiTheme,
) -> Vec<Span<'static>> {
    let mut spans = vec![
        Span::styled(author.to_owned(), Style::new().fg(rail).bold()),
        Span::styled(
            format!(" · {}", message.timestamp),
            Style::new().fg(theme.muted),
        ),
    ];
    if let Some(label) = delivery_label(message) {
        let color = match message.delivery {
            Some(DeliveryState::Unconfirmed) => theme.amber,
            Some(DeliveryState::Rejected | DeliveryState::Failed) => theme.danger,
            _ => theme.muted,
        };
        spans.push(Span::styled(format!(" · {label}"), Style::new().fg(color)));
    }
    spans
}

const APPROVAL_REFUSAL: &str = "This device has not approved you";

/// Inline delivery metadata. Approval refusals have a dedicated row.
fn delivery_label(message: &MessageView) -> Option<&'static str> {
    match message.delivery {
        Some(DeliveryState::Pending) => Some("Pending"),
        Some(DeliveryState::Delivered) => Some("Delivered"),
        Some(DeliveryState::Rejected) => Some("Rejected"),
        Some(DeliveryState::UnknownContact) => None,
        Some(DeliveryState::Unconfirmed) => Some("Unconfirmed"),
        Some(DeliveryState::Failed) => Some("Failed"),
        None => None,
    }
}

/// Paints the sender/focus rail alongside a card.
fn render_rail(frame: &mut Frame, area: Rect, color: ratatui::style::Color) {
    let rail = format!("{}\n", RAIL_GLYPH).repeat(area.height as usize);
    frame.render_widget(Paragraph::new(rail).style(Style::new().fg(color)), area);
}

fn card_padding() -> Padding {
    Padding::new(CARD_PAD_X, CARD_PAD_X, CARD_PAD_Y, CARD_PAD_Y)
}

fn padded_content_area(area: Rect, padding: u16) -> Option<Rect> {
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

fn card_rect(area: Rect) -> Option<Rect> {
    let width = area.width.saturating_sub(CARD_INSET.saturating_mul(2));
    if width == 0 || area.height == 0 {
        return None;
    }
    Some(Rect::new(
        area.x.saturating_add(CARD_INSET),
        area.y,
        width,
        area.height,
    ))
}

fn card_surface_rect(card_area: Rect) -> Option<Rect> {
    let width = card_area.width.saturating_sub(RAIL_WIDTH);
    if width == 0 {
        return None;
    }
    Some(Rect::new(
        card_area.x.saturating_add(RAIL_WIDTH),
        card_area.y,
        width,
        card_area.height,
    ))
}

fn draft_suffix(draft: &str, mut cells: usize) -> &str {
    for (index, glyph) in draft.grapheme_indices(true).rev() {
        let Some(left) = cells.checked_sub(glyph.width()) else {
            return &draft[index + glyph.len()..];
        };
        cells = left;
    }
    draft
}

/// Ratatui counts vertical padding but expects the inner wrapping width.
fn message_height(message: &MessageView, author: &str, width: u16, theme: &UiTheme) -> u16 {
    let inner = width.saturating_sub(CARD_PAD_X.saturating_mul(2)).max(1);
    let rows = message_card(message, author, theme.text, theme).line_count(inner);
    u16::try_from(rows).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    use super::*;
    use crate::{
        tui::tests::contact,
        tui::{
            action::ChatMode,
            components::props::ChatProps,
            config::UiConfig,
            model::{DeliveryState, MessageSender, MessageView},
            theme::UiTheme,
        },
    };

    #[test]
    fn empty_chat_invites_live_messaging_without_claiming_persistence() {
        let contact = contact(5);
        let text = render_chat_props(
            ChatProps {
                focused: true,
                mode: ChatMode::Normal,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &[],
                draft: "",
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            20,
        );
        assert!(text.contains("No messages yet"));
        assert!(!text.contains("Messaging is not implemented"));
        assert!(text.contains(&contact.compact_label()));
        assert!(!text.contains("demo"));
    }

    #[test]
    fn outgoing_messages_distinguish_receipts_from_uncertain_outcomes() {
        for (state, label) in [
            (DeliveryState::Pending, "Pending"),
            (DeliveryState::Delivered, "Delivered"),
            (DeliveryState::Rejected, "Rejected"),
            (
                DeliveryState::UnknownContact,
                "This device has not approved you",
            ),
            (DeliveryState::Unconfirmed, "Unconfirmed"),
            (DeliveryState::Failed, "Failed"),
        ] {
            let outgoing = message(MessageSender::Local, Some(state));
            assert!(render_messages(&[outgoing]).contains(label), "{label}");
        }
    }

    #[test]
    fn incoming_control_sequences_cannot_reach_terminal_cells() {
        let mut incoming = message(MessageSender::Contact, None);
        incoming.body = "before\u{1b}]52;c;payload\u{7}after".into();
        let text = render_messages(&[incoming]);
        assert!(text.contains("before") && text.contains("after"));
        assert!(!text.contains(['\u{1b}', '\u{7}']));
    }

    #[test]
    fn incoming_messages_have_no_delivery_status_label() {
        let incoming = message(MessageSender::Contact, None);
        let text = render_messages(&[incoming]);
        assert!(!text.contains("Pending"));
        assert!(!text.contains("Delivered"));
        assert!(!text.contains("Rejected"));
        assert!(!text.contains("Unconfirmed"));
        assert!(!text.contains("Failed"));
    }

    #[test]
    fn chat_renders_box_drawing_rails_with_matching_gaps_for_both_senders() {
        let contact = contact(5);
        let label = contact.compact_label();
        let messages = sample_messages();
        let buffer = render_chat_props_buffer(
            ChatProps {
                focused: true,
                mode: ChatMode::Normal,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &messages,
                draft: "",
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            20,
        );
        let theme = UiTheme::default();

        assert_rail_and_surface_touch(&buffer, &label, theme.muted, theme.message);
        assert_rail_and_surface_touch(&buffer, "You", theme.blue, theme.message);
    }

    #[test]
    fn chat_pins_messages_to_the_bottom() {
        let contact = contact(5);
        let label = contact.compact_label();
        let messages = sample_messages();
        let buffer = render_chat_props_buffer(
            ChatProps {
                focused: true,
                mode: ChatMode::Normal,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &messages,
                draft: "",
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            24,
        );

        let you_row = row_containing(&buffer, "You");
        let peer_row = row_containing(&buffer, &format!("{label} · 21:06"));
        assert!(peer_row < you_row);
        assert!(you_row >= buffer.area.height.saturating_sub(14));
    }

    #[test]
    fn chat_uses_single_row_gap_between_messages() {
        let contact = contact(5);
        let label = contact.compact_label();
        let messages = sample_messages();
        let buffer = render_chat_props_buffer(
            ChatProps {
                focused: true,
                mode: ChatMode::Normal,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &messages,
                draft: "",
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            24,
        );

        let peer_body = row_containing(&buffer, "First sample message");
        let peer_meta = row_containing(&buffer, &format!("{label} · 21:06"));
        let you_body = row_containing(&buffer, "Second sample message");
        let you_meta = row_containing(&buffer, "You · 21:07");
        assert!(peer_meta > peer_body);
        assert!(you_meta > you_body);
        assert_eq!(you_body, peer_meta + 4);
        assert!(
            row_text(&buffer, peer_meta + 2)
                .chars()
                .all(|character| character == ' ' || character == '│' || character == '|')
        );
    }

    #[test]
    fn chat_separates_composer_with_blank_row() {
        let contact = contact(5);
        let messages = sample_messages();
        let buffer = render_chat_props_buffer(
            ChatProps {
                focused: true,
                mode: ChatMode::Normal,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &messages,
                draft: "",
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            24,
        );

        let you_row = row_containing(&buffer, "You · 21:07");
        let draft_row = row_containing(&buffer, "Type a message…");
        assert!(draft_row > you_row + 2);

        let spacer_row = (you_row + 1..draft_row)
            .find(|&y| {
                let interior = row_text(&buffer, y);
                let trimmed =
                    interior.trim_matches(|character| character == '│' || character == '|');
                !trimmed.contains('│')
                    && !trimmed.contains('|')
                    && trimmed.chars().all(|character| character == ' ')
            })
            .expect("blank spacer row between last message and composer");
        assert!(spacer_row < draft_row);
    }

    #[test]
    fn wrapped_wide_message_keeps_its_delivery_line() {
        let mut item = message(MessageSender::Local, Some(DeliveryState::Delivered));
        item.body = "界".repeat(50);
        assert!(render_messages(&[item]).contains("You · 01:01 UTC"));
    }

    #[test]
    fn draft_window_preserves_clusters_and_the_cursor_at_the_right_edge() {
        assert_eq!(draft_suffix("abc界e\u{301}", 3), "界e\u{301}");
        let contact = contact(5);
        let draft = "界".repeat(70);
        let buffer = render_chat_props_buffer(
            ChatProps {
                focused: true,
                mode: ChatMode::Insert,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &[],
                draft: &draft,
                cursor: draft.chars().count(),
                scroll_offset: 0,
            },
            70,
            24,
        );
        assert!(buffer.content().iter().any(|cell| cell.symbol()
            == UiConfig::default().chat.cursor_glyph
            && cell.style().bg == Some(UiTheme::default().blue)));
    }

    #[test]
    fn composer_shows_a_highlighted_cursor_in_insert_mode() {
        let contact = contact(5);
        let draft = "a";
        let buffer = render_chat_props_buffer(
            ChatProps {
                focused: true,
                mode: ChatMode::Insert,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &[],
                draft,
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            24,
        );
        let theme = UiTheme::default();

        let cursor = (0..buffer.area.height)
            .flat_map(|y| (0..buffer.area.width).map(move |x| (x, y)))
            .find(|&(x, y)| {
                buffer[(x, y)].symbol() == "a" && buffer[(x, y)].style().bg == Some(theme.blue)
            });
        assert!(
            cursor.is_some(),
            "insert cursor should highlight its character"
        );
    }

    #[test]
    fn empty_insert_composer_renders_a_cursor_without_panicking() {
        let contact = contact(5);
        let buffer = render_chat_props_buffer(
            ChatProps {
                focused: true,
                mode: ChatMode::Insert,
                cursor_visible: true,
                contact: Some(&contact),
                messages: &[],
                draft: "",
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            24,
        );
        let theme = UiTheme::default();
        assert!(
            buffer
                .content()
                .iter()
                .any(|cell| cell.style().bg == Some(theme.blue))
        );
    }

    fn message(sender: MessageSender, delivery: Option<DeliveryState>) -> MessageView {
        MessageView {
            message_id: crate::protocol::MessageId::new([1; 16]),
            sender,
            timestamp: "01:01 UTC".into(),
            body: "hello".into(),
            delivery,
        }
    }

    fn sample_messages() -> Vec<MessageView> {
        vec![
            MessageView {
                message_id: crate::protocol::MessageId::new([1; 16]),
                sender: MessageSender::Contact,
                timestamp: "21:06".into(),
                body: "First sample message".into(),
                delivery: None,
            },
            MessageView {
                message_id: crate::protocol::MessageId::new([2; 16]),
                sender: MessageSender::Local,
                timestamp: "21:07".into(),
                body: "Second sample message".into(),
                delivery: Some(DeliveryState::Delivered),
            },
        ]
    }

    fn render_messages(messages: &[MessageView]) -> String {
        let contact = contact(5);
        render_chat_props(
            ChatProps {
                focused: true,
                mode: ChatMode::Normal,
                cursor_visible: true,
                contact: Some(&contact),
                messages,
                draft: "",
                cursor: 0,
                scroll_offset: 0,
            },
            70,
            20,
        )
    }

    fn render_chat_props(props: ChatProps<'_>, width: u16, height: u16) -> String {
        buffer_to_string(&render_chat_props_buffer(props, width, height))
    }

    fn render_chat_props_buffer(
        props: ChatProps<'_>,
        width: u16,
        height: u16,
    ) -> ratatui::buffer::Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                let config = UiConfig::default();
                let theme = UiTheme::default();
                render_chat(frame, frame.area(), props, &config.chat, &theme)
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

    fn assert_rail_and_surface_touch(
        buffer: &ratatui::buffer::Buffer,
        needle: &str,
        color: Color,
        message_color: Color,
    ) {
        for y in 0..buffer.area.height {
            let mut row = String::new();
            for x in 0..buffer.area.width {
                row.push_str(buffer[(x, y)].symbol());
            }
            if let Some(index) = row.find(needle) {
                let text_start = index as u16;
                let Some(rail_cell) = (0..text_start)
                    .rev()
                    .find(|&x| buffer[(x, y)].symbol() == RAIL_GLYPH)
                else {
                    continue;
                };
                assert_eq!(buffer[(rail_cell, y)].style().fg, Some(color),);
                let rail_end = rail_cell.saturating_add(RAIL_WIDTH);
                assert_eq!(buffer[(rail_end, y)].style().bg, Some(message_color),);
                return;
            }
        }
        panic!("rail not found for: {needle}");
    }

    fn row_containing(buffer: &ratatui::buffer::Buffer, needle: &str) -> u16 {
        for y in 0..buffer.area.height {
            if row_text(buffer, y).contains(needle) {
                return y;
            }
        }
        panic!("row not found for: {needle}");
    }

    fn row_text(buffer: &ratatui::buffer::Buffer, y: u16) -> String {
        let mut row = String::new();
        for x in 0..buffer.area.width {
            row.push_str(buffer[(x, y)].symbol());
        }
        row
    }
}
