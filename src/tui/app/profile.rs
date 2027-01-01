//! Profile actions use the same command/effect channel as chat. A stale
//! response cannot reopen a closed screen or confirm a different request.
use super::{Action, ProfileIntent, ProfileUpdate, TextEditor, TuiApp, UiEffect};
use crate::{
    domain::{
        account_profile::{ProfileRole, PublishId, RefreshId, RequestId, Retry, ShareId},
        contact::Alias,
        profile::{contains_secret, public_name},
    },
    tui::components::{
        form::Viewport,
        profile::ProfileProps,
        state::profile::{Control, Notice, Page, ProfileState, PublicationDraft},
    },
};

impl TuiApp {
    pub(crate) fn offer_setup(&mut self, created: bool) {
        if self.data.profile.name.is_none() {
            self.overlay.profile = Some(ProfileState::new(Page::Name {
                welcome: true,
                editor: TextEditor::default(),
            }));
        } else if created {
            self.open_profile();
        }
    }

    pub(super) fn open_profile(&mut self) {
        self.overlay.overlay = None;
        self.overlay.profile = Some(ProfileState::new(Page::Home));
    }

    pub(crate) fn profile_props(&self) -> Option<ProfileProps<'_>> {
        if self.overlay.settings_error.is_some() {
            return None;
        }
        Some(ProfileProps {
            view: &self.data.profile,
            state: self.overlay.profile.as_ref()?,
        })
    }

    pub(crate) fn profile_rendered(&mut self, viewport: Viewport) {
        let state = self.overlay.profile.as_mut().expect("rendered profile");
        state.viewport = Some(viewport);
        if state.scroll.is_some() {
            state.scroll = Some(viewport.offset);
        }
    }

    pub(super) fn update_profile(&mut self, action: Action) {
        let state = self.overlay.profile.as_mut().expect("open profile");
        if state.committing() {
            return;
        }
        if action == Action::CloseOverlay {
            if state.needs_cancel() {
                self.pending_effect = Some(UiEffect::Profile(ProfileIntent::Cancel));
            }
            self.overlay.profile = None;
            return;
        }
        if state.pending.is_some() || matches!(state.page, Page::UnsafeName) {
            return;
        }
        let view = &self.data.profile;
        let controls = state.controls(view);
        let frame = state.viewport.take();
        match action {
            Action::Navigate(delta) if !controls.is_empty() => {
                let count = isize::try_from(controls.len()).expect("bounded control count");
                state.selected = usize::try_from(
                    (isize::try_from(state.selected).unwrap() + isize::from(delta))
                        .rem_euclid(count),
                )
                .unwrap();
                state.scroll = None;
                state.notice = None;
                return;
            }
            Action::Page(delta) | Action::Navigate(delta) => {
                if let Some(frame) = frame {
                    state.scroll = Some(frame.advance(delta, matches!(action, Action::Page(_))));
                    state.viewport = Some(frame);
                }
                return;
            }
            Action::Activate | Action::ConfirmReview => {}
            _ => {
                state.viewport = frame;
                if state.editing(view) {
                    state.scroll = None;
                    state.viewport = None;
                    let result = match &mut state.page {
                        Page::Name { editor, .. } => edit_name(editor, action),
                        Page::Publish(draft) => {
                            edit_name(&mut draft.editor, action).and_then(|notice| {
                                let text = draft.editor.text();
                                if !text.is_empty() && public_name(text.into()).is_err() {
                                    return Err(SecretInput);
                                }
                                Ok(notice)
                            })
                        }
                        _ => unreachable!("only name editors accept text"),
                    };
                    match result {
                        Ok(notice) => state.notice = notice.map(Notice::Message),
                        Err(SecretInput) => *state = ProfileState::new(Page::UnsafeName),
                    }
                }
                return;
            }
        }
        if !frame.is_some_and(|frame| frame.enabled) {
            state.viewport = frame;
            return;
        }
        if state.page.review() != (action == Action::ConfirmReview) {
            state.viewport = frame;
            return;
        }
        let mut next = || {
            self.overlay.last_request = self
                .overlay
                .last_request
                .checked_add(1)
                .expect("profile request ID exhausted");
            RequestId(self.overlay.last_request)
        };
        use Control::*;
        let intent = match (&mut state.page, controls.get(state.selected)) {
            (Page::Home, Some(Edit)) => {
                let mut editor = TextEditor::default();
                if let Some(name) = &view.name {
                    editor.paste(name.as_str());
                }
                *state = ProfileState::new(Page::Name {
                    welcome: false,
                    editor,
                });
                return;
            }
            (Page::Home, Some(Share)) => {
                *state = ProfileState::new(Page::Share(vec![]));
                return;
            }
            (Page::Home, Some(Daily)) => {
                *state = ProfileState::new(Page::Daily(view.refresh_relays.clone()));
                return;
            }
            (Page::Home, Some(StopDaily)) => {
                *state = ProfileState::new(Page::StopDaily);
                ProfileIntent::HoldReview
            }
            (Page::Daily(relays), Some(DailyRelay(index))) => {
                toggle(relays, &view.sources[*index]);
                state.notice = None;
                return;
            }
            (Page::Daily(relays), Some(ReviewDaily)) => {
                if relays.is_empty() {
                    state.notice = Some("Select a search relay first.".into());
                    return;
                }
                ProfileIntent::ReviewRefresh(RefreshId(next()), relays.clone())
            }
            (Page::DailyReview(id, relays), None) => {
                ProfileIntent::ConfirmRefresh(*id, relays.clone())
            }
            (Page::StopDaily, None) => ProfileIntent::StopRefresh(next()),
            (Page::Home, Some(Publish)) => {
                *state = publication(view.name.as_ref());
                return;
            }
            (Page::Home, Some(Stop(kind))) => {
                *state = ProfileState::new(Page::Stop(*kind));
                ProfileIntent::HoldReview
            }
            (Page::Home | Page::Share(_), Some(Copy)) => ProfileIntent::Copy(next()),
            (Page::Name { editor, .. }, Some(Save | Publish)) => {
                let Ok(name) = Alias::new(editor.text().into()) else {
                    state.notice = Some("Enter a nonblank local name".into());
                    return;
                };
                ProfileIntent::Save(next(), name)
            }
            (Page::Share(hints), Some(Hint(index))) => {
                toggle(hints, &view.hints[*index]);
                state.notice = None;
                return;
            }
            (Page::Share(hints), Some(ReviewShare)) => {
                if hints.is_empty() {
                    state.notice = Some("Select a public hint first".into());
                    return;
                }
                ProfileIntent::ReviewShare(ShareId(next()), hints.clone())
            }
            (Page::Publish(draft), Some(Toggle(kind))) => {
                draft.toggle(*kind);
                state.scroll = None;
                state.notice = None;
                return;
            }
            (Page::Publish(_), Some(DraftName)) => {
                state.selected += 1;
                state.scroll = None;
                state.notice = None;
                return;
            }
            (Page::Publish(draft), Some(Target(kind, index))) => {
                let targets = draft.targets_mut(*kind).as_mut().expect("selected event");
                toggle(&mut targets.relays, &view.targets[*index]);
                return;
            }
            (Page::Publish(draft), Some(ToggleRetry(kind))) => {
                let targets = draft.targets_mut(*kind).as_mut().expect("selected event");
                targets.retry = match targets.retry {
                    Retry::Once => Retry::RetryTransient,
                    Retry::RetryTransient => Retry::Once,
                };
                return;
            }
            (Page::Publish(draft), Some(ReviewPublication)) => {
                let choice = match draft.choice() {
                    Ok(choice) => choice,
                    Err(message) => {
                        state.notice = Some(message.into());
                        state.scroll = None;
                        return;
                    }
                };
                if choice.name.is_some() {
                    *state = ProfileState::new(Page::Sources(choice));
                    ProfileIntent::HoldReview
                } else {
                    ProfileIntent::ReviewPublication(PublishId(next()), choice, vec![])
                }
            }
            (Page::Sources(choice), None) if view.role == ProfileRole::Primary => {
                ProfileIntent::ReviewPublication(
                    PublishId(next()),
                    choice.clone(),
                    choice.sources(&view.sources),
                )
            }
            (Page::ShareReview(id, profile), None) => {
                ProfileIntent::ConfirmShare(*id, profile.hints().to_vec())
            }
            (Page::PublishReview(id, preview), None) if view.role == ProfileRole::Primary => {
                ProfileIntent::ConfirmPublication(*id, preview.choice.clone())
            }
            (Page::Stop(kind), None) if view.role == ProfileRole::Primary => {
                ProfileIntent::Stop(next(), *kind)
            }
            _ => return,
        };
        state.pending = intent.request_id().map(|_| intent.clone());
        state.notice = None;
        self.pending_effect = Some(UiEffect::Profile(intent));
    }

    pub(super) fn apply_profile(&mut self, update: ProfileUpdate) {
        use ProfileUpdate::*;
        if let Snapshot(view) = update {
            let old = &self.data.profile;
            let changed = old.account != view.account
                || old.role != view.role
                || old.targets != view.targets
                || old.sources != view.sources
                || old.hints != view.hints;
            let daily_changed = old.refresh_pause != view.refresh_pause
                || old.refresh_relays != view.refresh_relays;
            let publication_paused = old.publication_pause != view.publication_pause;
            self.data.profile = view;
            if let Some(state) = self.overlay.profile.as_mut() {
                if state.committing() || matches!(state.page, Page::UnsafeName) {
                    return;
                }
                let blocked = self.data.profile.publication_pause.is_some()
                    && matches!(
                        state.page,
                        Page::Publish(_) | Page::Sources(_) | Page::PublishReview(..)
                    );
                if blocked
                    || changed
                    || (publication_paused && matches!(state.page, Page::Stop(_)))
                    || (daily_changed
                        && matches!(
                            state.page,
                            Page::Daily(_) | Page::DailyReview(..) | Page::StopDaily
                        ))
                {
                    if state.needs_cancel() {
                        self.pending_effect = Some(UiEffect::Profile(ProfileIntent::Cancel));
                    }
                    *state = ProfileState::new(Page::Home);
                    if !blocked {
                        state.notice = Some("Profile changed. Review again.".into());
                    }
                } else if matches!(state.page, Page::Home | Page::Name { .. }) {
                    state.selected = state
                        .selected
                        .min(state.controls(&self.data.profile).len().saturating_sub(1));
                }
            }
            return;
        }
        let Some(state) = self.overlay.profile.as_mut() else {
            return;
        };
        if let ReviewUnavailable(message) = update {
            *state = ProfileState::new(Page::Home);
            state.notice = Some(message.into());
            return;
        }
        // A completed preview remains revocable while awaiting the user,
        // before there is a pending confirmation.
        if let Failed(id, message) = update {
            let current = match state.page {
                Page::ShareReview(ShareId(id), _)
                | Page::PublishReview(PublishId(id), _)
                | Page::DailyReview(RefreshId(id), _) => Some(id),
                _ => state.pending.as_ref().and_then(ProfileIntent::request_id),
            };
            if current == Some(id) {
                if matches!(state.pending, Some(ProfileIntent::ReviewPublication(..))) {
                    *state = preparation_failed(message);
                    return;
                }
                if state.page.review() {
                    *state = ProfileState::new(Page::Home);
                }
                state.pending = None;
                state.notice = Some(message.into());
            }
            return;
        }
        let Some(pending) = state.pending.as_ref() else {
            return;
        };
        let notice = match (update, pending) {
            (Saved(id), ProfileIntent::Save(expected, name)) if id == *expected => {
                if matches!(state.page, Page::Name { welcome: true, .. }) {
                    let controls = state.controls(&self.data.profile);
                    self.overlay.profile = (controls.get(state.selected)
                        == Some(&Control::Publish))
                    .then(|| publication(Some(name)));
                    return;
                }
                "Local name saved"
            }
            (Copied(id), ProfileIntent::Copy(expected)) if id == *expected => "Nostr ID copied",
            (Shared(id), ProfileIntent::ConfirmShare(expected, _)) if id == *expected => {
                "Profile copied"
            }
            (Approved(id), ProfileIntent::ConfirmPublication(expected, ..)) if id == *expected => {
                "Publication approved"
            }
            (Stopped(id), ProfileIntent::Stop(expected, _)) if id == *expected => {
                "Stopped. Copies may remain."
            }
            (RefreshReady(id, relays), ProfileIntent::ReviewRefresh(expected, selected))
                if id == *expected =>
            {
                if &relays != selected {
                    *state = ProfileState::new(Page::Home);
                    state.notice = Some("Destinations changed. Review again.".into());
                    self.pending_effect = Some(UiEffect::Profile(ProfileIntent::Cancel));
                    return;
                }
                *state = ProfileState::new(Page::DailyReview(id, relays));
                return;
            }
            (RefreshSaved(id), ProfileIntent::ConfirmRefresh(expected, _)) if id == *expected => {
                "Daily name checks saved."
            }
            (RefreshStopped(id), ProfileIntent::StopRefresh(expected)) if id == *expected => {
                "Daily name checks stopped."
            }
            (ShareReady(id, profile), ProfileIntent::ReviewShare(expected, hints))
                if id == *expected
                    && profile.account() == self.data.profile.account
                    && profile.hints() == hints =>
            {
                *state = ProfileState::new(Page::ShareReview(id, profile));
                return;
            }
            (
                PublicationReady(id, preview),
                ProfileIntent::ReviewPublication(expected, choice, _),
            ) if id == *expected && self.data.profile.role == ProfileRole::Primary => {
                if preview.npub != self.data.profile.account.npub()
                    || preview.choice != *choice
                    || preview.devices.is_some() != choice.devices.is_some()
                    || preview
                        .metadata
                        .as_ref()
                        .map(|profile| profile.display_name.as_str())
                        != choice.name.as_ref().map(|(name, _)| name.as_str())
                {
                    *state = preparation_failed("Publication changed.");
                    self.pending_effect = Some(UiEffect::Profile(ProfileIntent::Cancel));
                    return;
                }
                *state = ProfileState::new(Page::PublishReview(id, preview));
                return;
            }
            _ => return,
        };
        *state = ProfileState::new(Page::Home);
        state.notice = Some(notice.into());
    }
}

fn preparation_failed(reason: &'static str) -> ProfileState {
    let mut state = ProfileState::new(Page::Home);
    state.notice = Some(Notice::PreparationFailed(reason));
    state
}

fn publication(name: Option<&Alias>) -> ProfileState {
    let mut draft = PublicationDraft::default();
    if let Some(name) = name
        && public_name(name.as_str().into()).is_ok()
    {
        draft.editor.paste(name.as_str());
    }
    ProfileState::new(Page::Publish(draft))
}

pub(super) fn toggle<T: PartialEq + Clone>(items: &mut Vec<T>, item: &T) {
    if let Some(index) = items.iter().position(|old| old == item) {
        items.remove(index);
    } else {
        items.push(item.clone());
    }
}

pub(super) struct SecretInput;

pub(super) fn edit_name(
    editor: &mut TextEditor,
    action: Action,
) -> Result<Option<&'static str>, SecretInput> {
    let mut candidate = editor.clone();
    edit_text(&mut candidate, action)?;
    let text = candidate.text();
    if !text.is_empty() && Alias::new(text.into()).is_err() {
        return Ok(Some("Invalid or unsafe name"));
    }
    *editor = candidate;
    Ok(None)
}

pub(super) fn edit_text(candidate: &mut TextEditor, action: Action) -> Result<(), SecretInput> {
    match action {
        Action::Paste(text) => candidate.paste(&text),
        Action::InsertChar(ch) => candidate.insert(ch),
        Action::MoveCursor(delta) => candidate.move_cursor(delta),
        Action::MoveCursorToStart => candidate.move_to_start(),
        Action::MoveCursorToEnd => candidate.move_to_end(),
        Action::Backspace => candidate.backspace(),
        Action::Delete => candidate.delete(),
        _ => return Ok(()),
    }
    let text = candidate.text();
    if contains_secret(text) {
        return Err(SecretInput);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
