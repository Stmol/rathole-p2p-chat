//! One monotonic request per friend flow. No network work happens until
//! Search, and only the current, fully displayed review can issue Confirm.
use super::{Action, FriendIntent, FriendUpdate, TextEditor, TuiApp, UiEffect, profile};
use crate::{
    domain::{
        contact::{Alias, KeyConfirmation},
        friend::{FriendId, MaskedInput},
        profile::MAX_PROFILE_BYTES,
    },
    tui::components::{
        form::Viewport,
        friend::FriendProps,
        state::friend::{Control, FriendState, Page},
    },
};

impl TuiApp {
    pub(crate) fn friend_needs_cancel(&self) -> bool {
        self.overlay
            .friend
            .as_ref()
            .is_some_and(FriendState::needs_cancel)
    }

    pub(crate) fn friend_props(&self) -> Option<FriendProps<'_>> {
        let state = self.overlay.friend.as_ref()?;
        if state.hidden || self.overlay.settings_error.is_some() {
            return None;
        }
        let contact = state
            .page
            .target()
            .and_then(|id| self.data.contacts.iter().find(|row| row.id() == id));
        Some(FriendProps { state, contact })
    }

    pub(crate) fn friend_rendered(&mut self, viewport: Viewport) {
        let state = self.overlay.friend.as_mut().expect("rendered friend");
        state.viewport = Some(viewport);
        state.scroll = Some(viewport.offset);
    }

    fn start_friend(&mut self, page: Page) {
        self.overlay.overlay = None;
        self.overlay.last_request = self
            .overlay
            .last_request
            .checked_add(1)
            .expect("request ID exhausted");
        self.overlay.friend = Some(FriendState::new(FriendId(self.overlay.last_request), page));
    }

    pub(super) fn open_friend(&mut self) {
        if let Some(state) = &mut self.overlay.friend {
            self.overlay.overlay = None;
            state.hidden = false;
        } else {
            self.start_friend(Page::Input(TextEditor::default()));
        }
    }

    pub(super) fn open_friend_details(&mut self) {
        if let Some(id) = self.active_id() {
            if self.overlay.friend.is_some() {
                self.status = Some("f Open search and Esc to close it first".into());
                self.overlay.overlay = None;
                return;
            }
            self.start_friend(Page::Details(id));
        } else {
            self.status = Some("Select a contact first".into());
        }
    }

    pub(super) fn update_friend(&mut self, action: Action) {
        let state = self.overlay.friend.as_mut().expect("open friend");
        if state.committing() {
            return;
        }
        let id = state.id;
        if action == Action::CloseOverlay {
            if state.needs_cancel() {
                self.pending_effect = Some(UiEffect::Friend(FriendIntent::Cancel(id)));
            }
            self.overlay.friend = None;
            return;
        }
        if action == Action::AddFriend && matches!(state.page, Page::Searching(_)) {
            state.hidden = true;
            return;
        }
        let contact = state
            .page
            .target()
            .and_then(|target| self.data.contacts.iter().find(|row| row.id() == target));
        let frame = state.viewport;
        match action {
            Action::Navigate(delta) if matches!(state.page, Page::Details(_)) => {
                if let Some(row) = contact {
                    let count = isize::try_from(Control::for_contact(row).len()).unwrap();
                    state.selected = usize::try_from(
                        (isize::try_from(state.selected).unwrap() + isize::from(delta))
                            .rem_euclid(count),
                    )
                    .unwrap();
                    state.scroll = None;
                    state.viewport = None;
                }
                return;
            }
            Action::Navigate(delta) | Action::Page(delta) => {
                if let Some(view) = frame {
                    state.scroll = Some(view.advance(delta, matches!(action, Action::Page(_))));
                }
                return;
            }
            Action::ToggleHint(index) => {
                if let Page::Destinations(destinations, selected) = &mut state.page
                    && let Some(hint) = destinations.hints.get(index)
                {
                    profile::toggle(selected, hint);
                    state.viewport = None;
                    state.scroll = None;
                }
                return;
            }
            Action::Activate | Action::ConfirmReview | Action::ComparedKey => {
                if !frame.is_some_and(|view| view.enabled) {
                    return;
                }
            }
            _ => {
                match &mut state.page {
                    Page::Input(editor) => {
                        if profile::edit_text(editor, action).is_err()
                            || editor.text().len() > MAX_PROFILE_BYTES
                            || editor.text().chars().any(char::is_control)
                        {
                            state.show(Page::Result(
                                "Invalid or unsafe input discarded".into(),
                                vec![],
                            ));
                        }
                    }
                    Page::Alias(_, editor, notice) => match profile::edit_name(editor, action) {
                        Ok(message) => *notice = message,
                        Err(_) => state.show(Page::Result(
                            "Invalid or unsafe alias discarded".into(),
                            vec![],
                        )),
                    },
                    _ => return,
                }
                state.scroll = None;
                state.viewport = None;
                return;
            }
        }
        let (intent, next) = match (&mut state.page, action) {
            (Page::Input(editor), Action::Activate) if !editor.text().is_empty() => (
                FriendIntent::Preview(id, MaskedInput::new(editor.text().into())),
                Page::Preparing,
            ),
            (Page::Details(target), Action::Activate) => {
                let Some(row) = contact else { return };
                let controls = Control::for_contact(row);
                let Some(control) = controls.get(state.selected) else {
                    return;
                };
                match control {
                    Control::Edit => {
                        let mut editor = TextEditor::default();
                        if let Some(alias) = &row.alias {
                            editor.paste(alias.as_str());
                        }
                        let target = *target;
                        state.show(Page::Alias(target, editor, None));
                        return;
                    }
                    Control::Copy => (
                        FriendIntent::Copy(id, *target, row.account_id.expect("verified friend")),
                        Page::Committing,
                    ),
                    Control::Refresh => (FriendIntent::Refresh(id, *target), Page::Preparing),
                    Control::RefreshName => {
                        let account = row.account_id.expect("verified friend");
                        (
                            FriendIntent::RefreshName(id, *target, account),
                            Page::PreparingName(account),
                        )
                    }
                    Control::Recheck => (FriendIntent::Recheck(id, *target), Page::Preparing),
                }
            }
            (Page::Alias(target, editor, None), Action::Activate) if contact.is_some() => {
                let alias = (!editor.text().is_empty())
                    .then(|| Alias::new(editor.text().into()).expect("validated editor"));
                (FriendIntent::Rename(id, *target, alias), Page::Committing)
            }
            (Page::Destinations(dest, selected), Action::Activate)
                if !dest.configured.is_empty() || !selected.is_empty() =>
            {
                (
                    FriendIntent::Search(id, selected.clone()),
                    Page::Searching(dest.clone()),
                )
            }
            (
                Page::Review {
                    preview,
                    confirmation,
                    ..
                },
                Action::ComparedKey,
            ) if confirmation.is_none() => {
                *confirmation = Some(KeyConfirmation::Compared(preview.account));
                state.viewport = None;
                return;
            }
            (
                Page::Review {
                    preview,
                    confirmation: Some(key),
                    ..
                },
                Action::ConfirmReview,
            ) => (
                FriendIntent::Confirm(id, preview.action, *key),
                Page::Committing,
            ),
            _ => return,
        };
        state.show(next);
        self.pending_effect = Some(UiEffect::Friend(intent));
    }

    pub(super) fn apply_friend(&mut self, update: FriendUpdate) {
        let Some(state) = self
            .overlay
            .friend
            .as_mut()
            .filter(|state| state.id == update.id())
        else {
            return;
        };
        let next = match (update, &state.page) {
            (FriendUpdate::Destinations(_, dest), Page::PreparingName(account))
                if dest.profile_only
                    && dest.account == Some(*account)
                    && dest.name.is_none()
                    && dest.hints.is_empty()
                    && dest.configured == self.data.profile.sources =>
            {
                Page::Destinations(dest, vec![])
            }
            (FriendUpdate::Destinations(_, dest), Page::Preparing) if !dest.profile_only => {
                Page::Destinations(dest, vec![])
            }
            (FriendUpdate::Destinations(_, _), Page::Preparing | Page::PreparingName(_)) => {
                self.pending_effect = Some(UiEffect::Friend(FriendIntent::Cancel(state.id)));
                Page::Result(
                    "Account or destinations changed. Start again.".into(),
                    vec![],
                )
            }
            (FriendUpdate::Review(_, preview, sources), Page::Searching(dest)) => {
                if dest.profile_only
                    || dest
                        .account
                        .is_some_and(|account| account != preview.account)
                    || dest.name != preview.name
                {
                    Page::Result(
                        "Unexpected account or address. Search again.".into(),
                        sources,
                    )
                } else {
                    Page::Review {
                        confirmation: dest.account.map(|_| KeyConfirmation::Pinned),
                        preview,
                        sources,
                    }
                }
            }
            (
                FriendUpdate::Finished(_, message, sources),
                Page::Searching(_) | Page::Committing,
            )
            | (
                FriendUpdate::Failed(_, message, sources),
                Page::Preparing
                | Page::PreparingName(_)
                | Page::Destinations(..)
                | Page::Searching(_)
                | Page::Review { .. }
                | Page::Committing,
            ) => Page::Result(message, sources),
            _ => return,
        };
        state.show(next);
    }
}

#[cfg(test)]
mod tests;
