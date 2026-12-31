//! One pending review per session. A returned preview carries no authority.
//! Replacing it drops any DNS future but leaves authorised publication alone.
use super::{ContactRepository, SessionRuntime, UiCommand};
#[cfg(test)]
mod tests;
use crate::{
    application::{
        contacts::ContactBook,
        discovery::{
            publication::{CheckedRequest, OwnerRequest, RENEWAL_WINDOW, Receipt, Review},
            sharing::SharePreview,
        },
    },
    domain::{
        account_profile::{
            ProfileIntent, ProfileRole, ProfileUpdate, ProfileView, PublishId, Renewal, ShareId,
            Status,
        },
        nostr::{NostrPolicy, RelayHint},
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
            hints: policy
                .rows()
                .iter()
                .filter_map(|row| RelayHint::parse(row.relay().as_str()).ok())
                .collect(),
            targets: policy
                .rows()
                .iter()
                .filter(|row| row.publish && role == ProfileRole::Primary)
                .map(|row| row.relay().clone())
                .collect(),
            publication: self.status_at(Timestamp::now())?,
        })
    }
}

enum Preview {
    Share(ShareId, SharePreview),
    Publication(PublishId, Box<Review>),
}
pub(super) enum Event {
    Wake,
    Checked(ShareId, Result<SharePreview>),
    Owner(PublishId, Result<Box<CheckedRequest>>),
    Submitted(Result<Result<Receipt>, tokio::task::JoinError>),
}

type ProfileCheck = Pin<Box<dyn Future<Output = Event> + Send + Sync>>;

pub(super) struct ProfileSession {
    preview: Option<Preview>,
    checking: Option<ProfileCheck>,
    sending: JoinSet<Result<Receipt>>,
    wake: Option<Instant>,
    #[cfg(not(test))]
    clipboard: Option<arboard::Clipboard>,
    #[cfg(test)]
    clipboard: Vec<String>,
    #[cfg(test)]
    fail_copy: bool,
}

impl ProfileSession {
    pub(super) fn new(resume: bool) -> Self {
        Self {
            preview: None,
            checking: None,
            sending: JoinSet::new(),
            wake: resume.then(Instant::now),
            clipboard: Default::default(),
            #[cfg(test)]
            fail_copy: false,
        }
    }

    /// Keep ownership on platforms that serve selections from this process.
    pub(super) fn copy(&mut self, text: String) -> Result<()> {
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
        self.checking = Some(Box::pin(async move {
            Event::Owner(id, check.await.map(Box::new))
        }));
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
                    Some(check) => check.await,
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
    fn schedule(&mut self, status: Option<&Status>, now: Timestamp) {
        self.wake = status.and_then(|status| {
            let boundary = match status.renewal {
                Renewal::Current => status.expires_at - RENEWAL_WINDOW,
                Renewal::Due => status.expires_at,
                Renewal::Expired => return None,
            };
            let next = status
                .targets
                .iter()
                .filter(|_| self.sending.is_empty())
                .filter_map(|row| row.due.map(|time| time.as_secs()))
                .fold(boundary, u64::min);
            Some(Instant::now() + Duration::from_secs(next.saturating_sub(now.as_secs())))
        });
    }
}

impl<R: ContactRepository> SessionRuntime<R> {
    fn refresh_profile(&mut self) -> Result<()> {
        let view = self
            .repository
            .book()
            .profile_view(self.settings.settings().nostr())?;
        self.profile
            .schedule(view.publication.as_ref(), Timestamp::now());
        self.emit(UiCommand::Profile(ProfileUpdate::Snapshot(view)));
        Ok(())
    }

    pub(super) fn handle_profile_event(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Owner(id, result) => {
                self.profile.checking = None;
                let result = result.and_then(|checked| {
                    self.settings.verify_current()?;
                    checked.commit(self.repository.book())
                });
                self.refresh_profile()?;
                let update = match result {
                    Ok(Some(review)) => {
                        let preview = review.preview();
                        self.profile.preview = Some(Preview::Publication(id, Box::new(review)));
                        ProfileUpdate::PublicationReady(id, preview)
                    }
                    Ok(None) => ProfileUpdate::Approved(id),
                    Err(_) => ProfileUpdate::Failed(
                        id.0,
                        "Publication check failed. Verify settings, credentials, clock and status.",
                    ),
                };
                self.emit(UiCommand::Profile(update));
                return Ok(());
            }
            Event::Checked(id, result) => {
                self.profile.checking = None;
                let update = match result {
                    Ok(preview) if self.settings.verify_current().is_ok() => {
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
                if self.profile.sending.is_empty() {
                    match self.repository.book().reserve_publication() {
                        Ok(items) => {
                            for item in items {
                                self.profile.sending.spawn(item.send());
                            }
                        }
                        Err(_) => {
                            self.refresh_profile()?;
                            self.profile.wake = None;
                            self.emit(UiCommand::ShowStatus("Publication paused. Verify settings and storage before restarting.".into()));
                            return Ok(());
                        }
                    }
                }
            }
        }
        self.refresh_profile()
    }

    pub(super) fn handle_profile(&mut self, intent: ProfileIntent) -> Result<()> {
        use ProfileIntent::*;
        use ProfileUpdate as Update;
        self.profile.checking = None;
        let prior = self.profile.preview.take();
        let Some(request) = intent.request_id() else {
            return Ok(());
        };
        let settings = &self.settings;
        let book = self.repository.book();
        let view = book.profile_view(settings.settings().nostr())?;
        let unchanged = || {
            settings
                .verify_current()
                .map_err(|_| "Settings changed. Restart before reviewing again.")
        };
        let primary = || {
            if view.role == ProfileRole::Primary {
                Ok(())
            } else {
                Err("Only the primary can control publication.")
            }
        };
        let result = (|| -> Result<Option<ProfileUpdate>, &'static str> {
            Ok(Some(match intent {
                Cancel => unreachable!("cancellation has no request ID"),
                Save(id, name) => {
                    book.offline(|db, snapshot| db.set_display_name(snapshot, name))
                        .map_err(|_| "Could not save the local name cleanly. Check Profile.")?;
                    Update::Saved(id)
                }
                Copy(id) => {
                    self.profile
                        .copy(view.account.npub())
                        .map_err(|_| "Could not copy Nostr ID.")?;
                    Update::Copied(id)
                }
                ReviewShare(id, hints) => {
                    unchanged()?;
                    if hints.is_empty() || !hints.iter().all(|hint| view.hints.contains(hint)) {
                        return Err("Select configured public hints.");
                    }
                    self.profile.checking = Some(Box::pin(async move {
                        #[cfg(not(test))]
                        let check = SharePreview::prepare(view.account, &hints);
                        #[cfg(test)]
                        let check = SharePreview::fixture(view.account, &hints);
                        Event::Checked(id, check.await)
                    }));
                    return Ok(None);
                }
                ConfirmShare(id, hints) => {
                    unchanged()?;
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
                        .copy(text)
                        .map_err(|_| "Could not copy profile.")?;
                    Update::Shared(id)
                }
                ReviewPublication(id, relays, retry) => {
                    primary()?;
                    unchanged()?;
                    if relays.is_empty() || relays.iter().any(|relay| !view.targets.contains(relay))
                    {
                        return Err("Select eligible publication destinations.");
                    }
                    self.profile
                        .check_owner(book, id, OwnerRequest::Prepare(relays, retry));
                    return Ok(None);
                }
                ConfirmPublication(id, relays, retry) => {
                    primary()?;
                    unchanged()?;
                    let Some(Preview::Publication(current, review)) = prior else {
                        return Err("Review publication again.");
                    };
                    if current != id || review.relays() != relays || review.retry() != retry {
                        return Err("Publication choices changed. Review again.");
                    }
                    self.profile
                        .check_owner(book, id, OwnerRequest::Approve(review));
                    return Ok(None);
                }
                Stop(id) => {
                    primary()?;
                    book.stop_publication()
                        .map_err(|_| "Could not verify stop. Check publication status.")?;
                    Update::Stopped(id)
                }
            }))
        })();
        self.refresh_profile()?;
        if let Some(update) =
            result.unwrap_or_else(|message| Some(Update::Failed(request, message)))
        {
            self.emit(UiCommand::Profile(update));
        }
        Ok(())
    }
}
