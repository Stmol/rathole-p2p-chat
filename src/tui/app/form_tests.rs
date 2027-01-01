//! Drive a full render between key presses as the terminal loop does.
use super::TuiApp;
use crate::tui::{
    input::action_for_event,
    ui::{self, RenderedFrame},
};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};

pub(super) fn frame(app: &mut TuiApp, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let mut result = RenderedFrame::Resize;
    terminal
        .draw(|frame| result = ui::render(frame, app))
        .unwrap();
    result.input_context(app);
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}
pub(super) fn keys(app: &mut TuiApp, keys: &[KeyCode]) {
    for key in keys {
        frame(app, 40, 12);
        let event = Event::Key(KeyEvent::new(*key, KeyModifiers::NONE));
        app.update(action_for_event(Some(app.input_context()), event));
    }
}
