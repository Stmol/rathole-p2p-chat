//! Profile actions use the same command/effect channel as chat. A stale
//! response cannot reopen a closed screen or confirm a different request.
use super::{Action, ProfileIntent, ProfileUpdate, TextEditor, TuiApp, UiEffect};
use crate::{
    domain::{
        account_profile::{ProfileRole, PublishId, RequestId, Retry, ShareId},
        contact::Alias,
        profile::contains_secret,
    },
    tui::components::{
        form::Viewport,
        profile::ProfileProps,
        state::profile::{Control, Page, ProfileState},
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
            self.show_identity();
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
        if state.stopping() {
            return;
        }
        if action == Action::CloseOverlay {
            if state.pending.is_some() || state.page.review() {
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
                if state.editing()
                    && let Page::Name { editor, .. } = &mut state.page
                {
                    state.scroll = None;
                    state.viewport = None;
                    match edit_name(editor, action) {
                        Ok(notice) => state.notice = notice,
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
            (Page::Home, Some(Publish)) => {
                *state = publication();
                return;
            }
            (Page::Home, Some(Stop)) => {
                *state = ProfileState::new(Page::Stop);
                return;
            }
            (Page::Home | Page::Share(_), Some(Copy)) => ProfileIntent::Copy(next()),
            (Page::Name { editor, .. }, Some(Save | SaveAndPublish)) => {
                let Ok(name) = Alias::new(editor.text().into()) else {
                    state.notice = Some("Enter a nonblank local name");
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
                    state.notice = Some("Select a public hint first");
                    return;
                }
                ProfileIntent::ReviewShare(ShareId(next()), hints.clone())
            }
            (Page::Publish { targets, .. }, Some(Target(index))) => {
                toggle(targets, &view.targets[*index]);
                state.notice = None;
                return;
            }
            (Page::Publish { retry, .. }, Some(ToggleRetry)) => {
                *retry = match retry {
                    Retry::Once => Retry::RetryTransient,
                    Retry::RetryTransient => Retry::Once,
                };
                return;
            }
            (Page::Publish { targets, retry }, Some(ReviewPublication)) => {
                if targets.is_empty() {
                    state.notice = Some("Select a relay first");
                    return;
                }
                ProfileIntent::ReviewPublication(PublishId(next()), targets.clone(), *retry)
            }
            (Page::ShareReview(id, profile), None) => {
                ProfileIntent::ConfirmShare(*id, profile.hints().to_vec())
            }
            (Page::PublishReview(id, preview), None) if view.role == ProfileRole::Primary => {
                ProfileIntent::ConfirmPublication(*id, preview.relays.clone(), preview.retry)
            }
            (Page::Stop, None) if view.role == ProfileRole::Primary => ProfileIntent::Stop(next()),
            _ => return,
        };
        state.pending = Some(intent.clone());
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
                || old.hints != view.hints;
            self.data.profile = view;
            if let Some(state) = self.overlay.profile.as_mut() {
                if state.stopping() || matches!(state.page, Page::UnsafeName) {
                    return;
                }
                if self.data.profile.publication_pause.is_some()
                    && matches!(state.page, Page::Publish { .. } | Page::PublishReview(..))
                {
                    *state = ProfileState::new(Page::Home);
                } else if changed {
                    *state = ProfileState::new(Page::Home);
                    state.notice = Some("Profile changed. Review again.");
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
        // A completed preview remains revocable while awaiting the user,
        // before there is a pending confirmation.
        if let Failed(id, message) = update {
            let current = match state.page {
                Page::ShareReview(ShareId(id), _) | Page::PublishReview(PublishId(id), _) => {
                    Some(id)
                }
                _ => state.pending.as_ref().and_then(ProfileIntent::request_id),
            };
            if current == Some(id) {
                if state.page.review() {
                    *state = ProfileState::new(Page::Home);
                }
                state.pending = None;
                state.notice = Some(message);
            }
            return;
        }
        let Some(pending) = state.pending.as_ref() else {
            return;
        };
        let notice = match (update, pending) {
            (Saved(id), ProfileIntent::Save(expected, _)) if id == *expected => {
                if matches!(state.page, Page::Name { welcome: true, .. }) {
                    self.overlay.profile = (state.selected == 1).then(publication);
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
            (Stopped(id), ProfileIntent::Stop(expected)) if id == *expected => {
                "Stopped. Copies may remain."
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
                ProfileIntent::ReviewPublication(expected, targets, retry),
            ) if id == *expected
                && preview.npub == self.data.profile.account.npub()
                && preview.relays == *targets
                && preview.retry == *retry
                && self.data.profile.role == ProfileRole::Primary =>
            {
                *state = ProfileState::new(Page::PublishReview(id, preview));
                return;
            }
            _ => return,
        };
        *state = ProfileState::new(Page::Home);
        state.notice = Some(notice);
    }
}

fn publication() -> ProfileState {
    ProfileState::new(Page::Publish {
        targets: vec![],
        retry: Retry::Once,
    })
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
