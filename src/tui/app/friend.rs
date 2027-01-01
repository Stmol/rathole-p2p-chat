//! One monotonic request per friend flow. No network work happens until
//! Search, and only the current, fully displayed review can issue Confirm.
use super::{Action, FriendIntent, FriendUpdate, TextEditor, TuiApp, UiEffect, profile};
use crate::{
    domain::{
        contact::{Alias, KeyConfirmation},
        friend::{FriendId, LookupMode, MaskedInput},
        profile::MAX_PROFILE_BYTES,
    },
    tui::components::{
        form::Viewport,
        friend::FriendProps,
        state::friend::{Control, FriendState, Page, ResultContext},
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
        let contact = state.target().and_then(|id| self.contact(id));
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
        if action == Action::AddFriend && state.searching() {
            state.hidden = true;
            return;
        }
        let contact = state
            .target()
            .and_then(|target| self.data.contacts.iter().find(|row| row.id() == target));
        let frame = state.viewport;
        match action {
            Action::Navigate(delta)
                if matches!(state.page, Page::Details(_) | Page::Candidates(..)) =>
            {
                let count = match &state.page {
                    Page::Candidates(rows, _) => Some(rows.len()),
                    _ => contact.map(|row| Control::for_contact(row).len()),
                };
                if let Some(count) = count {
                    let count = isize::try_from(count).expect("bounded selection");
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
                match &mut state.page {
                    Page::Indexes {
                        choices, selected, ..
                    } => {
                        let Some(relay) = choices.get(index) else {
                            return;
                        };
                        profile::toggle(selected, relay);
                    }
                    Page::Destinations(destinations, selected) => {
                        let Some(hint) = destinations.hints.get(index) else {
                            return;
                        };
                        profile::toggle(selected, hint);
                    }
                    _ => return,
                }
                state.viewport = None;
                state.scroll = None;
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
                                ResultContext::General,
                                "Invalid or unsafe input discarded".into(),
                                vec![],
                            ));
                        }
                    }
                    Page::Alias(_, editor, notice) => match profile::edit_name(editor, action) {
                        Ok(message) => *notice = message,
                        Err(_) => state.show(Page::Result(
                            ResultContext::General,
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
            (Page::Indexes { selected, .. }, Action::Activate) => (
                FriendIntent::SearchNames(id, selected.clone()),
                Page::SearchingNames,
            ),
            (Page::Candidates(rows, _), Action::Activate) => {
                let account = rows[state.selected].account;
                (
                    FriendIntent::SelectCandidate(id, account),
                    Page::PreparingCandidate(account),
                )
            }
            (Page::Destinations(dest, selected), Action::Activate) => (
                FriendIntent::Search(id, selected.clone()),
                Page::Searching(dest.clone()),
            ),
            (
                Page::Review {
                    preview,
                    confirmation,
                    ..
                },
                Action::ComparedKey,
            ) if confirmation.is_none() => {
                *confirmation = Some(KeyConfirmation::Compared(preview.account));
                // Require a new frame for y, retaining the dimensions so a
                // resize between comparison and confirmation restarts review.
                state
                    .viewport
                    .as_mut()
                    .expect("displayed comparison")
                    .enabled = false;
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
            (FriendUpdate::NoIndexes(_), Page::Preparing) => Page::Result(
                ResultContext::NameSearch,
                "No indexes available. Enable Search in Relays → Nostr.".into(),
                vec![],
            ),
            (FriendUpdate::Indexes(_, query, choices), Page::Preparing) => Page::Indexes {
                query,
                choices,
                selected: vec![],
            },
            (FriendUpdate::Candidates(_, rows, sources), Page::SearchingNames) => {
                Page::candidates(rows, sources)
            }
            (FriendUpdate::Destinations(_, dest), Page::PreparingCandidate(account))
                if dest.mode == LookupMode::Candidate
                    && dest.account == Some(*account)
                    && dest.name.is_none()
                    && dest.configured == self.data.profile.sources =>
            {
                Page::Destinations(dest, vec![])
            }
            (FriendUpdate::Destinations(_, dest), Page::PreparingName(account))
                if dest.mode == LookupMode::ProfileOnly
                    && dest.account == Some(*account)
                    && dest.name.is_none()
                    && dest.hints.is_empty()
                    && dest.configured == self.data.profile.sources =>
            {
                Page::Destinations(dest, vec![])
            }
            (FriendUpdate::Destinations(_, dest), Page::Preparing)
                if matches!(dest.mode, LookupMode::Direct(_) | LookupMode::Address) =>
            {
                Page::Destinations(dest, vec![])
            }
            (
                FriendUpdate::Destinations(_, _),
                Page::Preparing | Page::PreparingName(_) | Page::PreparingCandidate(_),
            ) => {
                self.pending_effect = Some(UiEffect::Friend(FriendIntent::Cancel(state.id)));
                Page::Result(
                    ResultContext::General,
                    "Account or destinations changed. Start again.".into(),
                    vec![],
                )
            }
            (FriendUpdate::Review(_, preview, sources), Page::Searching(dest)) => {
                if dest.mode == LookupMode::ProfileOnly
                    || dest
                        .account
                        .is_some_and(|account| account != preview.account)
                    || dest.name != preview.name
                {
                    self.pending_effect = Some(UiEffect::Friend(FriendIntent::Cancel(state.id)));
                    Page::Result(
                        ResultContext::General,
                        "Unexpected account or address. Search again.".into(),
                        sources,
                    )
                } else {
                    Page::Review {
                        confirmation: (matches!(
                            dest.mode,
                            LookupMode::Direct(_) | LookupMode::Address
                        ) && dest.account.is_some())
                        .then_some(KeyConfirmation::Pinned),
                        preview,
                        sources,
                    }
                }
            }
            (FriendUpdate::DeviceListUnavailable(_, message, sources), Page::Searching(_)) => {
                Page::Result(ResultContext::DeviceListUnavailable, message, sources)
            }
            (FriendUpdate::ContactResult(_, contact, message, sources), Page::Searching(_)) => {
                Page::Result(ResultContext::Contact(contact), message, sources)
            }
            (
                FriendUpdate::Finished(_, message, sources)
                | FriendUpdate::Failed(_, message, sources),
                Page::SearchingNames,
            ) => Page::Result(ResultContext::NameSearch, message, sources),
            (
                FriendUpdate::Finished(_, message, sources),
                Page::Searching(_) | Page::Committing,
            ) => Page::Result(ResultContext::General, message, sources),
            (FriendUpdate::Failed(_, message, sources), _)
                if state.needs_cancel() || state.committing() =>
            {
                Page::Result(ResultContext::General, message, sources)
            }
            _ => return,
        };
        state.show(next);
    }
}

#[cfg(test)]
mod tests;
