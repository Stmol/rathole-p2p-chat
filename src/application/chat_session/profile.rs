//! One pending review per session. A returned preview carries no authority.
//! Replacing it drops any DNS future but leaves authorised publication alone.
use super::{ContactRepository, SessionRuntime, UiCommand};
#[cfg(test)]
mod tests;
use crate::{
    application::{
        contacts::ContactBook,
        discovery::{
            metadata::Refusal,
            publication::{
                RENEWAL_WINDOW, Receipt,
                review::{CheckedRequest, OwnerRequest, Review},
            },
            sharing::SharePreview,
        },
    },
    domain::{
        account_profile::{
            Kind, MetadataStatus, ProfileIntent, ProfileRole, ProfileUpdate, ProfileView,
            PublishId, REFRESH_PAUSE, RefreshId, Renewal, RequestId, SETTINGS_PAUSE, ShareId,
            Status,
        },
        nostr::{NostrPolicy, Relay, RelayHint},
    },
    storage::sqlite::Role,
};
use anyhow::{Result, bail};
use nostr::types::Timestamp;
use std::pin::Pin;
use std::{future::pending, time::Duration};
use tokio::{
    task::JoinSet,
    time::{Instant, sleep_until},
};

pub(super) fn hints(policy: &NostrPolicy) -> Vec<RelayHint> {
    policy
        .rows()
        .iter()
        .filter_map(|row| RelayHint::parse(row.relay().as_str()).ok())
        .collect()
}

impl ContactBook {
    pub(in crate::application) fn profile_view(&self, policy: &NostrPolicy) -> Result<ProfileView> {
        let snapshot = self.current()?;
        let role = match snapshot.local.role() {
            Role::Owner(_) => ProfileRole::Primary,
            Role::Linked(_) => ProfileRole::Linked,
            Role::Pending(_) => bail!("Complete device linking before opening Profile"),
        };
        Ok(ProfileView {
            account: snapshot.local.account(),
            name: snapshot.display_name.clone(),
            role,
            hints: hints(policy),
            sources: policy.search().relays().to_vec(),
            targets: policy
                .publication_relays()
                .filter(|_| role == ProfileRole::Primary)
                .cloned()
                .collect(),
            publication: self.status_at(Timestamp::now())?,
            metadata: self.metadata_status()?,
            publication_pause: None,
            failed_stops: self.failed_stops.clone(),
            refresh_relays: snapshot.profiles.refresh_relays().iter().cloned().collect(),
            refresh_pause: None,
        })
    }
}

enum Preview {
    Local,
    Share(ShareId, SharePreview),
    Publication(PublishId, Box<Review>),
    Refresh(RefreshId, Vec<Relay>),
}
pub(super) enum Event {
    Wake,
    Checked(ShareId, Result<SharePreview>),
    Owner(PublishId, Result<Box<CheckedRequest>>),
    Submitted(Result<Result<Receipt>, tokio::task::JoinError>),
}

type ProfileCheck = Pin<Box<dyn Future<Output = Event> + Send + Sync>>;

const RESERVATION_FAILED: &str =
    "Could not reserve publication. Paused until restart. Check settings and storage.";
const SETTINGS_CHANGED: &str = "Settings changed. Review destinations again.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Share(ShareId),
    Publish(PublishId),
    Refresh(RefreshId),
}

pub(super) struct ProfileSession {
    preview: Option<Preview>,
    checking: Option<(Check, ProfileCheck)>,
    sending: JoinSet<Result<Receipt>>,
    wake: Option<Instant>,
    publication_pause: Option<&'static str>,
    #[cfg(not(test))]
    clipboard: Option<arboard::Clipboard>,
    #[cfg(test)]
    clipboard: Vec<String>,
    #[cfg(test)]
    fail_copy: bool,
}

impl ProfileSession {
    pub(super) fn reviewing(&self) -> bool {
        self.preview.is_some() || self.checking.is_some()
    }

    pub(super) fn new(resume: bool) -> Self {
        Self {
            preview: None,
            checking: None,
            sending: JoinSet::new(),
            wake: resume.then(Instant::now),
            publication_pause: None,
            clipboard: Default::default(),
            #[cfg(test)]
            fail_copy: false,
        }
    }

    pub(super) fn copy_account(
        &mut self,
        account: crate::domain::identity::AccountId,
    ) -> Result<()> {
        self.write_clipboard(account.npub())
    }

    /// Only the checked account and consumed share review reach this writer.
    fn write_clipboard(&mut self, text: String) -> Result<()> {
        #[cfg(not(test))]
        {
            if self.clipboard.is_none() {
                self.clipboard = Some(arboard::Clipboard::new()?);
            }
            self.clipboard
                .as_mut()
                .expect("opened clipboard")
                .set_text(text)?;
        }
        #[cfg(test)]
        {
            anyhow::ensure!(!self.fail_copy, "simulated clipboard failure");
            self.clipboard.push(text);
        }
        Ok(())
    }

    fn check_owner(&mut self, book: &ContactBook, id: PublishId, request: OwnerRequest) {
        let check = request.check(book);
        self.checking = Some((
            Check::Publish(id),
            Box::pin(async move { Event::Owner(id, check.await.map(Box::new)) }),
        ));
    }

    pub(super) async fn next(&mut self) -> Event {
        tokio::select! {
            _ = async {
                match self.wake {
                    Some(at) => sleep_until(at).await,
                    None => pending().await,
                }
            } => Event::Wake,
            event = async {
                match &mut self.checking {
                    Some((_, check)) => check.await,
                    None => pending().await,
                }
            } => event,
            Some(result) = self.sending.join_next() => Event::Submitted(result),
        }
    }

    pub(super) async fn shutdown(&mut self) {
        self.checking = None;
        self.sending.shutdown().await;
    }

    /// A retry must not race the receipt from its own reservation. Only
    /// renewal and expiry can wake a round while any sockets are active.
    fn schedule(
        &mut self,
        status: Option<&Status>,
        metadata: Option<&MetadataStatus>,
        now: Timestamp,
    ) {
        let boundary = status.and_then(|status| match status.renewal {
            Renewal::Current => Some(status.expires_at - RENEWAL_WINDOW),
            Renewal::Due => Some(status.expires_at),
            Renewal::ClockBehind | Renewal::Expired => None,
        });
        let pending = status
            .into_iter()
            .flat_map(|job| &job.targets)
            .chain(metadata.into_iter().flat_map(|job| &job.targets))
            .filter(|_| self.sending.is_empty())
            .filter_map(|row| row.due.map(|time| time.as_secs()));
        self.wake = pending
            .chain(boundary)
            .min()
            .filter(|_| self.publication_pause.is_none())
            .map(|next| Instant::now() + Duration::from_secs(next.saturating_sub(now.as_secs())));
    }
}

impl<R: ContactRepository> SessionRuntime<R> {
    pub(super) fn invalidate_profile(&mut self, hints: bool, publish: bool) {
        self.cancel_review(SETTINGS_CHANGED, |check| match check {
            Check::Share(id) if hints => Some(id.0),
            Check::Publish(id) if publish => Some(id.0),
            Check::Refresh(id) if publish => Some(id.0),
            _ => None,
        });
    }

    fn cancel_review(
        &mut self,
        reason: &'static str,
        affected: impl FnOnce(Check) -> Option<RequestId>,
    ) {
        let current = self
            .profile
            .checking
            .as_ref()
            .map(|(check, _)| *check)
            .or_else(|| {
                self.profile
                    .preview
                    .as_ref()
                    .and_then(|preview| match preview {
                        Preview::Share(id, _) => Some(Check::Share(*id)),
                        Preview::Publication(id, _) => Some(Check::Publish(*id)),
                        Preview::Refresh(id, _) => Some(Check::Refresh(*id)),
                        // Local reviews end with an explicit transition from
                        // the TUI. A publication failure can leave Stop Daily open.
                        Preview::Local => None,
                    })
            });
        let Some(id) = current.and_then(affected) else {
            return;
        };
        self.profile.checking = None;
        self.profile.preview = None;
        self.emit(UiCommand::Profile(ProfileUpdate::Failed(id, reason)));
    }

    pub(super) fn pause_profile(&mut self) {
        self.invalidate_profile(true, true);
        self.profile.publication_pause = Some(SETTINGS_PAUSE);
        self.refresh.pause(REFRESH_PAUSE);
        self.profile.wake = None;
        if !self.profile.sending.is_empty() {
            self.repository.book().cancel_publications();
        }
    }

    pub(super) fn refresh_profile(&mut self) -> Result<()> {
        let mut view = self
            .repository
            .book()
            .profile_view(self.settings.settings().nostr())?;
        if view.role == ProfileRole::Primary {
            view.publication_pause = self.profile.publication_pause;
        }
        view.refresh_pause = self.refresh.paused;
        self.profile.schedule(
            view.publication.as_ref(),
            view.metadata.as_ref(),
            Timestamp::now(),
        );
        self.emit(UiCommand::Profile(ProfileUpdate::Snapshot(view)));
        Ok(())
    }

    pub(super) fn handle_profile_event(&mut self, event: Event) -> Result<()> {
        if !self.settings_available() {
            return Ok(());
        }
        match event {
            Event::Owner(id, result) => {
                if !matches!(&self.profile.checking, Some((Check::Publish(current), _)) if *current == id)
                {
                    return Ok(());
                }
                self.profile.checking = None;
                let result = result.and_then(|checked| checked.commit(self.repository.book()));
                self.refresh_profile()?;
                let update = match result {
                    Ok(Some(review)) => {
                        let preview = review.preview();
                        self.profile.preview = Some(Preview::Publication(id, Box::new(review)));
                        ProfileUpdate::PublicationReady(id, preview)
                    }
                    Ok(None) => ProfileUpdate::Approved(id),
                    Err(error) => ProfileUpdate::Failed(
                        id.0,
                        error.downcast_ref::<Refusal>().map_or(
                            "Publication check failed. Verify settings, credentials, clock and status.",
                            |refusal| refusal.0,
                        ),
                    ),
                };
                self.emit(UiCommand::Profile(update));
                return Ok(());
            }
            Event::Checked(id, result) => {
                if !matches!(&self.profile.checking, Some((Check::Share(current), _)) if *current == id)
                {
                    return Ok(());
                }
                self.profile.checking = None;
                let update = match result {
                    Ok(preview) => {
                        let public = preview.profile().clone();
                        self.profile.preview = Some(Preview::Share(id, preview));
                        ProfileUpdate::ShareReady(id, public)
                    }
                    _ => ProfileUpdate::Failed(
                        id.0,
                        "Could not verify public hints. Check settings and DNS.",
                    ),
                };
                self.emit(UiCommand::Profile(update));
                return Ok(());
            }
            Event::Submitted(result) => {
                if result?
                    .and_then(|receipt| self.repository.book().record_submission(receipt))
                    .is_err()
                {
                    self.emit(UiCommand::ShowStatus(
                        "Publication not confirmed. Check Profile for relay status.".into(),
                    ));
                }
            }
            Event::Wake => {
                if self.profile.publication_pause.is_none() && self.profile.sending.is_empty() {
                    match self.repository.book().reserve_publication() {
                        Ok(items) => {
                            for item in items {
                                self.profile.sending.spawn(item.send());
                            }
                        }
                        Err(_) => {
                            self.profile.publication_pause = Some(RESERVATION_FAILED);
                            self.cancel_review(RESERVATION_FAILED, |check| match check {
                                Check::Publish(id) => Some(id.0),
                                Check::Share(_) | Check::Refresh(_) => None,
                            });
                            self.refresh_profile()?;
                            self.emit(UiCommand::ShowStatus(RESERVATION_FAILED.into()));
                            return Ok(());
                        }
                    }
                }
            }
        }
        self.refresh_profile()
    }

    pub(super) fn handle_profile(&mut self, intent: ProfileIntent) -> Result<()> {
        self.refresh.yield_to_foreground();
        use ProfileIntent::*;
        use ProfileUpdate as Update;
        if matches!(
            intent,
            ReviewShare(..)
                | ConfirmShare(..)
                | ReviewPublication(..)
                | ConfirmPublication(..)
                | ReviewRefresh(..)
                | ConfirmRefresh(..)
        ) && !self.settings_available()
        {
            self.emit(UiCommand::Profile(Update::Failed(
                intent.request_id().expect("settings-dependent request"),
                "Settings unavailable. Restart before reviewing again.",
            )));
            return Ok(());
        }
        self.profile.checking = None;
        let prior = self.profile.preview.take();
        if matches!(intent, HoldReview) {
            self.profile.preview = Some(Preview::Local);
            return Ok(());
        }
        let Some(request) = intent.request_id() else {
            return Ok(());
        };
        if matches!(intent, ReviewPublication(..) | ConfirmPublication(..))
            && let Some(reason) = self.profile.publication_pause
        {
            self.emit(UiCommand::Profile(Update::Failed(request, reason)));
            return Ok(());
        }
        let settings = &self.settings;
        if matches!(intent, ReviewRefresh(..) | ConfirmRefresh(..))
            && let Some(reason) = self.refresh.paused
        {
            self.emit(UiCommand::Profile(Update::Failed(request, reason)));
            return Ok(());
        }
        let mut changes_refresh = false;
        let book = self.repository.book();
        let view = book.profile_view(settings.settings().nostr())?;
        let primary = || {
            if view.role == ProfileRole::Primary {
                Ok(())
            } else {
                Err("Only the primary can control publication.")
            }
        };
        let result = (|| -> Result<Option<ProfileUpdate>, &'static str> {
            Ok(Some(match intent {
                HoldReview | Cancel => unreachable!("local transitions have no request ID"),
                ReviewRefresh(id, selected) => {
                    if selected.is_empty()
                        || selected.iter().enumerate().any(|(i, relay)| {
                            !view.sources.contains(relay) || selected[..i].contains(relay)
                        })
                    {
                        return Err("Select enabled search relays for daily checks.");
                    }
                    self.profile.preview = Some(Preview::Refresh(id, selected.clone()));
                    Update::RefreshReady(id, selected)
                }
                ConfirmRefresh(id, selected) => {
                    let Some(Preview::Refresh(previous, reviewed)) = prior else {
                        return Err("Review daily checks again.");
                    };
                    if previous != id
                        || reviewed != selected
                        || !selected.iter().all(|relay| view.sources.contains(relay))
                    {
                        return Err(SETTINGS_CHANGED);
                    }
                    changes_refresh = true;
                    book.offline(|db, snapshot| db.set_refresh_relays(snapshot, &reviewed))
                        .map_err(|_| "Could not save daily checks cleanly. Check Profile.")?;
                    Update::RefreshSaved(id)
                }
                StopRefresh(id) => {
                    changes_refresh = true;
                    book.offline(|db, snapshot| db.set_refresh_relays(snapshot, &[]))
                        .map_err(|_| "Could not verify Stop. Check Profile.")?;
                    Update::RefreshStopped(id)
                }
                Save(id, name) => {
                    book.offline(|db, snapshot| db.set_display_name(snapshot, name))
                        .map_err(|_| "Could not save the local name cleanly. Check Profile.")?;
                    Update::Saved(id)
                }
                Copy(id) => {
                    self.profile
                        .copy_account(view.account)
                        .map_err(|_| "Could not copy Nostr ID.")?;
                    Update::Copied(id)
                }
                ReviewShare(id, hints) => {
                    if hints.is_empty() || !hints.iter().all(|hint| view.hints.contains(hint)) {
                        return Err("Select configured public hints.");
                    }
                    self.profile.checking = Some((
                        Check::Share(id),
                        Box::pin(async move {
                            #[cfg(not(test))]
                            let check = SharePreview::prepare(view.account, &hints);
                            #[cfg(test)]
                            let check = SharePreview::fixture(view.account, &hints);
                            Event::Checked(id, check.await)
                        }),
                    ));
                    return Ok(None);
                }
                ConfirmShare(id, hints) => {
                    let Some(Preview::Share(current, review)) = prior else {
                        return Err("Review the selected hints again.");
                    };
                    if current != id || !hints.iter().all(|hint| view.hints.contains(hint)) {
                        return Err("Hint selection changed. Review again.");
                    }
                    let text = review
                        .approve(view.account, &hints)
                        .map_err(|_| "Could not approve this profile. Review again.")?;
                    self.profile
                        .write_clipboard(text)
                        .map_err(|_| "Could not copy profile.")?;
                    Update::Shared(id)
                }
                ReviewPublication(id, choice, sources) => {
                    primary()?;
                    if (choice.devices.is_some() && view.failed_stops.contains(&Kind::Roster))
                        || (choice.name.is_some() && view.failed_stops.contains(&Kind::Metadata))
                    {
                        return Err("Retry Stop before approving this publication.");
                    }
                    if sources != choice.sources(&view.sources) {
                        return Err(SETTINGS_CHANGED);
                    }
                    self.profile
                        .check_owner(book, id, OwnerRequest::Prepare(choice, sources));
                    return Ok(None);
                }
                ConfirmPublication(id, choice) => {
                    primary()?;
                    let Some(Preview::Publication(current, review)) = prior else {
                        return Err("Review publication again.");
                    };
                    if current != id || review.choice() != choice {
                        return Err("Publication choices changed. Review again.");
                    }
                    self.profile
                        .check_owner(book, id, OwnerRequest::Approve(review));
                    return Ok(None);
                }
                Stop(id, kind) => {
                    primary()?;
                    book.stop_publication(kind)
                        .map_err(|_| "Could not verify stop. Check publication status.")?;
                    Update::Stopped(id)
                }
            }))
        })();
        if changes_refresh {
            if result.is_err() && !book.current()?.profiles.refresh_relays().is_empty() {
                self.refresh
                    .pause("Daily checks paused. Check storage and restart.");
            }
            self.contacts.reconcile_profiles(book)?;
            if self.friend.reading_profile() {
                self.invalidate_friend("Daily permission changed. Review the name check again.");
            }
            self.publish_contacts();
        }
        self.refresh_profile()?;
        if let Some(update) =
            result.unwrap_or_else(|message| Some(Update::Failed(request, message)))
        {
            self.emit(UiCommand::Profile(update));
        }
        Ok(())
    }
}
