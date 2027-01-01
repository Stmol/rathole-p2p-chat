//! Shared, full-frame forms. Only a drawn viewport can authorise a
//! decision. Reviews advance at most one visible page and restart on reflow.
use crate::tui::{
    config::OverlayConfig,
    theme::{UiTheme, panel_block_with_theme},
};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};

/// Measure bounded single-line notices with the same word wrapping used to
/// draw them. Ratatui's line_count API is behind an unstable feature.
pub(super) fn wrapped_notice(line: Line<'_>, width: u16) -> (Paragraph<'_>, u16) {
    let columns = line.width();
    let paragraph = Paragraph::new(line).wrap(Wrap { trim: true });
    if columns <= usize::from(width) {
        return (paragraph, 1);
    }
    let mut buffer = Buffer::empty(Rect::new(
        0,
        0,
        width,
        u16::try_from(columns).expect("bounded notice"),
    ));
    (&paragraph).render(buffer.area, &mut buffer);
    let rows = buffer
        .content()
        .chunks(usize::from(width))
        .take_while(|row| row.iter().any(|cell| cell.symbol() != " "))
        .count();
    (
        paragraph,
        u16::try_from(rows).expect("bounded by notice height"),
    )
}

/// Only a rendered frame can enable an action. Reflow restarts long reviews.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Viewport {
    pub width: usize,
    pub height: usize,
    pub offset: usize,
    pub max: usize,
    pub enabled: bool,
}
impl Viewport {
    pub fn advance(&self, delta: i16, page: bool) -> usize {
        let step = if page { self.height } else { 1 };
        self.offset
            .saturating_add_signed(isize::from(delta.signum()) * isize::try_from(step).unwrap())
            .min(self.max)
    }
}

pub(super) struct Document {
    width: usize,
    body: Rect,
    help: Rect,
    pub lines: Vec<Line<'static>>,
}
impl Document {
    pub fn open(
        frame: &mut Frame,
        area: Rect,
        title: &'static str,
        config: &OverlayConfig,
        theme: &UiTheme,
    ) -> Self {
        let area = area.centered(
            Constraint::Length(config.identity_width),
            Constraint::Fill(1),
        );
        let block = panel_block_with_theme(theme, title, true);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let [body, help] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
        let width = usize::from(body.width);
        Self {
            width,
            body,
            help,
            lines: Vec::new(),
        }
    }

    // Use the rendered cell width for both scrolling and consent. Dropping
    // whitespace or abbreviating a URL would change the reviewed value.
    pub fn push(&mut self, text: &str, style: Style) {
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

    pub fn viewport(
        &self,
        last: Option<Viewport>,
        scroll: Option<usize>,
        review: bool,
        selection: Option<(usize, usize)>,
        show_end: bool,
    ) -> Viewport {
        let width = self.width;
        let height = usize::from(self.body.height);
        let max = self.lines.len().saturating_sub(height);
        let resized = last.is_some_and(|last| last.width != width || last.height != height);
        let auto = if show_end {
            max
        } else {
            selection.map_or(0, |(start, end)| start.min(end.saturating_sub(height)))
        };
        let offset = if resized && review {
            0
        } else {
            scroll.unwrap_or(auto).min(max)
        };
        let enabled = if review {
            offset == max
        } else {
            selection.is_some_and(|(start, end)| start >= offset && end <= offset + height)
        };
        Viewport {
            width,
            height,
            offset,
            max,
            enabled,
        }
    }

    pub fn draw(self, frame: &mut Frame, view: Viewport, hint: &str, theme: &UiTheme) -> Viewport {
        let rows: Vec<_> = self
            .lines
            .into_iter()
            .skip(view.offset)
            .take(view.height)
            .collect();
        frame.render_widget(Paragraph::new(rows), self.body);
        frame.render_widget(
            Paragraph::new(hint).style(Style::new().fg(theme.green)),
            self.help,
        );
        view
    }
}

pub(super) fn date(seconds: u64) -> String {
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
