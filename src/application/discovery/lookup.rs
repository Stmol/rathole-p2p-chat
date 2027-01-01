//! Preview has no network effects. Running a search owns no database or
//! contact-book borrow. Only the current request can finish or consume a
//! review. Applying results writes signed evidence before exposing a review.
//! Address bindings are historical associations, not persistent badges.
//! A decision owns the post-search snapshot until cancellation or a single
//! commit. The profile lock stays with the session throughout human review.

pub(crate) mod names;

use crate::{
    application::contacts::{ContactBook, WriteFailure},
    domain::{
        contact::{
            ApprovalAction, ApprovalPreview, ApprovalRefusal, ContactId, KeyConfirmation,
            Permission, ReviewedDevice,
        },
        friend::{Destinations, LookupMode},
        identity::AccountId,
        nostr::{Relay, RelayHint, SearchRelays},
        profile::{PublicProfile, contains_encoded_key, contains_secret},
    },
    invitation::VerifiedInvitation,
    network::{
        discovery::{self, DEADLINE, Observations, Source},
        nip05::Identifier,
    },
    storage::{
        account,
        sqlite::{Conversion, Snapshot, evidence::Binding, profiles::CachedProfile},
    },
};
use anyhow::{Context, Result, bail, ensure};
use nostr::{event::Kind, types::Timestamp};
use std::future::Future;
use tokio::{sync::watch, time::Instant};

enum Target {
    Public(PublicProfile),
    Candidate(names::Selected),
    Name(Identifier),
    Refresh(ContactId, Binding),
}

pub struct Search {
    remaining: usize,
    target: Target,
    relays: SearchRelays,
    request: Request,
}

struct Request {
    cancelled: watch::Receiver<()>,
    configured: SearchRelays,
    index: Option<RelayHint>,
}

fn policy(book: &ContactBook) -> Result<(SearchRelays, Option<RelayHint>)> {
    let (_, settings) = book.lock.settings(book.profile)?.inspect()?;
    let policy = settings.nostr();
    Ok((policy.search(), policy.additional_name_index()))
}

impl Request {
    fn new(book: &mut ContactBook) -> Result<Self> {
        book.cancel_lookup();
        let (configured, index) = policy(book)?;
        Ok(Self {
            configured,
            index,
            cancelled: book.lookup.subscribe(),
        })
    }

    fn check(&self, book: &ContactBook) -> Result<()> {
        ensure!(
            self.cancelled.same_channel(&book.lookup.subscribe())
                && !self.cancelled.has_changed()?,
            ApprovalRefusal::Stale
        );
        let (configured, index) = policy(book)?;
        ensure!(
            configured == self.configured && index == self.index,
            ApprovalRefusal::Stale
        );
        Ok(())
    }
}

impl ContactBook {
    pub fn preview_search(&mut self, text: &str) -> Result<Search> {
        ensure!(!contains_secret(text), "expected a public identifier");
        let target = if text.contains('@') {
            ensure!(!contains_encoded_key(text), "expected a public address");
            let name = Identifier::parse(text)?;
            // Re-entering an existing name cannot authorise disclosing its
            // replacement key. Use the same pinned check as explicit refresh.
            if let Some((&id, _)) = self
                .current()?
                .discovery
                .evidence
                .bindings
                .iter()
                .find(|(_, binding)| binding.name == name)
            {
                return self.preview_refresh(id);
            }
            Target::Name(name)
        } else {
            Target::Public(PublicProfile::parse(text)?)
        };
        self.preview(target)
    }

    pub fn preview_refresh(&mut self, id: ContactId) -> Result<Search> {
        let binding = self
            .current()?
            .discovery
            .evidence
            .bindings
            .get(&id)
            .context("contact has no verified address association")?
            .clone();
        self.preview(Target::Refresh(id, binding))
    }

    pub fn cancel_lookup(&mut self) {
        self.lookup.send_replace(());
    }

    fn preview(&mut self, target: Target) -> Result<Search> {
        let request = Request::new(self)?;
        request.preview(self, target)
    }

    pub fn bound_name(&self, id: ContactId) -> Result<Option<&str>> {
        Ok(self
            .current()?
            .discovery
            .evidence
            .bindings
            .get(&id)
            .map(|b| b.name.as_str()))
    }
}

impl Request {
    fn preview(self, book: &ContactBook, target: Target) -> Result<Search> {
        Ok(Search {
            remaining: book.current()?.discovery.evidence.remaining(),
            target,
            relays: self.configured.clone(),
            request: self,
        })
    }
}

impl Search {
    pub(crate) fn recheck(&self) -> Option<(ContactId, &str)> {
        match &self.target {
            Target::Refresh(id, binding) => Some((*id, binding.name.as_str())),
            Target::Name(_) | Target::Public(_) | Target::Candidate(_) => None,
        }
    }

    pub(crate) fn check(&self, book: &ContactBook) -> Result<()> {
        self.request.check(book)
    }
    pub(crate) fn pinned_account(&self) -> Option<AccountId> {
        match &self.target {
            Target::Public(profile) => Some(profile.account()),
            Target::Refresh(_, binding) => Some(binding.account),
            Target::Name(_) | Target::Candidate(_) => None,
        }
    }
    fn identifier(&self) -> Option<&Identifier> {
        match &self.target {
            Target::Public(_) | Target::Candidate(_) => None,
            Target::Refresh(_, binding) => Some(&binding.name),
            Target::Name(name) => Some(name),
        }
    }
    pub fn destinations(&self) -> &[Relay] {
        self.roster_relays().relays()
    }
    fn roster_relays(&self) -> &SearchRelays {
        if matches!(self.target, Target::Candidate(_)) {
            &self.request.configured
        } else {
            &self.relays
        }
    }
    pub(crate) fn preview(&self) -> Destinations {
        let mode = match &self.target {
            Target::Public(profile) => LookupMode::Direct(profile.format()),
            Target::Name(_) | Target::Refresh(..) => LookupMode::Address,
            Target::Candidate(_) => LookupMode::Candidate,
        };
        let configured = self.destinations().to_vec();
        let hints = self
            .hints()
            .iter()
            .filter(|hint| {
                !configured
                    .iter()
                    .any(|relay| relay.url() == hint.relay().url())
            })
            .cloned()
            .collect();
        Destinations {
            mode,
            account: match &self.target {
                Target::Candidate(selected) => Some(selected.account),
                _ => self.pinned_account(),
            },
            name: self.identifier().map(|name| name.as_str().to_owned()),
            configured,
            hints,
        }
    }
    pub fn hints(&self) -> &[RelayHint] {
        match &self.target {
            Target::Public(p) => p.hints(),
            Target::Candidate(selected) => selected.index.as_slice(),
            _ => &[],
        }
    }
    pub fn approve_hint(&mut self, index: usize) -> Result<()> {
        let hint = self
            .hints()
            .get(index)
            .context("unknown search hint")?
            .clone();
        self.relays.approve_hint(&hint)
    }

    pub async fn run(self, expected: Option<AccountId>) -> Result<Completion> {
        self.resolve(expected, |name| async move { name.resolve().await })
            .await
    }

    #[cfg(test)]
    pub(in crate::application) async fn resolve_fixture(
        self,
        key: AccountId,
    ) -> Result<Completion> {
        self.resolve(None, |name| async move { name.resolve_fixture(key).await })
            .await
    }

    #[cfg(test)]
    pub(in crate::application) async fn timeout_fixture(self) -> Result<Completion> {
        self.resolve(None, |_| std::future::pending()).await
    }

    async fn resolve<F: Future<Output = Result<AccountId>>>(
        self,
        expected: Option<AccountId>,
        resolve: impl FnOnce(Identifier) -> F,
    ) -> Result<Completion> {
        // A single current request owns this budget. A replacement cancels
        // the previous generation before it can apply any observations.
        let roster_rows = self.destinations().len() * discovery::MAX_MESSAGES;
        ensure!(roster_rows > 0, "no roster destinations selected");
        let profile_rows = self.relays.relays().len() * discovery::MAX_MESSAGES;
        let with_profile = !matches!(self.target, Target::Public(_))
            || roster_rows + profile_rows <= self.remaining;
        let needed = roster_rows + if with_profile { profile_rows } else { 0 };
        ensure!(
            needed <= self.remaining,
            "discovery requires {needed} free evidence rows, only {} remain",
            self.remaining
        );
        let deadline = Instant::now() + DEADLINE;
        let mut cancel = self.request.cancelled.clone();
        let work = async {
            let name = self.identifier();
            let account = match &self.target {
                Target::Public(profile) => profile.account(),
                Target::Candidate(selected) => selected.account,
                Target::Name(_) | Target::Refresh(..) => {
                    let resolved = tokio::time::timeout_at(
                        deadline,
                        resolve(name.expect("address search").clone()),
                    )
                    .await
                    .context("NIP-05 deadline exceeded")
                    .and_then(|v| v);
                    match resolved {
                        Ok(account) => account,
                        Err(error) if matches!(self.target, Target::Refresh(..)) => {
                            return Ok(Reply::Unavailable(error));
                        }
                        Err(error) => return Err(error),
                    }
                }
            };
            if let Target::Refresh(_, binding) = &self.target
                && binding.account != account
            {
                return Ok(Reply::Reassigned);
            }
            ensure!(
                expected.is_none_or(|key| key == account),
                "discovery key does not match expected npub"
            );
            let observations = discovery::collect(
                self.roster_relays(),
                account,
                with_profile.then_some(&self.relays),
                deadline,
            )
            .await;
            Ok(Reply::Collected(account, observations))
        };
        let reply = tokio::select! {
            biased;
            _=cancel.changed()=>bail!("discovery request cancelled"),
            result=work=>result?,
        };
        Ok(Completion {
            search: self,
            reply,
        })
    }
}

enum Reply {
    Collected(AccountId, Observations),
    Unavailable(anyhow::Error),
    Reassigned,
}

#[must_use]
pub struct Completion {
    search: Search,
    reply: Reply,
}

pub struct Report {
    pub(crate) confirmed_profile: Option<ContactId>,
    pub sources: Vec<Source>,
    pub outcome: Outcome,
    pub(crate) profile_warning: Option<&'static str>,
}

pub enum Outcome {
    Search(Result<Box<Review>>),
    Verified(ContactId),
    Unavailable(ContactId, anyhow::Error),
    Reassigned(ContactId),
}

impl Completion {
    pub fn apply(self, book: &mut ContactBook) -> Result<Report> {
        let pinned = self.search.pinned_account();
        let Search {
            request, target, ..
        } = self.search;
        request.check(book)?;
        let current = book.current()?;
        let (name, refresh, selected) = match target {
            Target::Public(_) => (None, None, None),
            Target::Candidate(selected) => (None, None, Some(selected)),
            Target::Name(name) => (Some(name), None, None),
            Target::Refresh(id, binding) => {
                ensure!(
                    current.discovery.evidence.bindings.get(&id) == Some(&binding),
                    "address association changed during refresh"
                );
                (Some(binding.name), Some(id), None)
            }
        };
        let (key, observations) = match self.reply {
            Reply::Collected(key, observations) => (key, observations),
            Reply::Unavailable(error) => {
                return Ok(Report {
                    confirmed_profile: None,
                    sources: vec![],
                    profile_warning: None,
                    outcome: Outcome::Unavailable(refresh.expect("refresh only"), error),
                });
            }
            Reply::Reassigned => {
                let id = refresh.expect("refresh only");
                book.offline(|db, snapshot| db.set_binding(snapshot, id, None))?;
                return Ok(Report {
                    confirmed_profile: None,
                    sources: vec![],
                    profile_warning: None,
                    outcome: Outcome::Reassigned(id),
                });
            }
        };
        ensure!(
            pinned.is_none_or(|account| account == key),
            ApprovalRefusal::Stale
        );
        let local = current.approval(key).map(|a| a.verified());
        let history = current
            .discovery
            .evidence
            .history
            .get(&key)
            .map_or(&[][..], Vec::as_slice);
        let now = Timestamp::now();
        let mut selection = observations.select(local, history, now)?;
        if let Some(selected) = &selected {
            ensure!(selected.account == key, ApprovalRefusal::Stale);
            selection.profile = selection.profile.and_then(|candidate| {
                if let Some(proof) = &candidate {
                    let event = proof.event();
                    ensure!(
                        event.id == selected.id || event.created_at > selected.created_at,
                        "profile conflicts with or predates the selected index event"
                    );
                }
                Ok(candidate)
            });
        }
        if key == current.local.account() {
            super::friend_profile::retain_latest_profiles(&mut selection.barriers);
        }
        if key == current.local.account()
            && let super::metadata::Preflight::Withdraw =
                super::metadata::check_history(current, &selection.barriers)?
        {
            book.stop_publication(crate::domain::account_profile::Kind::Metadata)?;
            bail!(super::metadata::UNSAFE);
        }
        let active = current
            .approval(key)
            .and_then(|approval| approval.active().first())
            .map(|peer| current.owner(peer).expect("active grant").contact);
        let mut profile =
            book.friend_profile(key, &mut selection.barriers, selection.profile, now)?;
        if let Some(selected) = selected {
            if let Some(cache) = &profile.cache {
                if cache.metadata().id() != selected.id {
                    profile.warning =
                        Some("Profile changed since the name search. Review the current details.");
                }
            } else if profile.warning.is_none() {
                profile.warning = Some("Name from the index could not be confirmed by key.");
            }
        } else if !selection
            .sources
            .iter()
            .any(|source| source.kind == Kind::Metadata)
        {
            profile.warning = Some("Name lookup skipped. Insufficient evidence space");
        }
        let confirmed_profile = active.filter(|_| profile.cache.is_some());
        book.remember_history(
            key,
            &selection.barriers,
            confirmed_profile.zip(profile.cache.as_ref()),
        )?;
        let binding = name
            .map(|name| -> Result<Binding> {
                let proof = profile.proof?.context("missing signed profile")?;
                proof.check_binding(&name)?;
                Ok(Binding {
                    account: key,
                    name,
                    proof,
                })
            })
            .transpose();
        let outcome = match refresh {
            Some(id) => match binding {
                Ok(Some(binding)) => {
                    book.offline(|db, snapshot| db.set_binding(snapshot, id, Some(&binding)))?;
                    Outcome::Verified(id)
                }
                Ok(None) => unreachable!("refresh always has a name"),
                Err(error) => Outcome::Unavailable(id, error),
            },
            None => {
                let snapshot = book.current()?;
                Outcome::Search(binding.and_then(|binding| {
                    let event = selection.roster?;
                    ensure!(event.account() == key, ApprovalRefusal::Stale);
                    snapshot.check_replay(&event)?;
                    Ok(Box::new(Review {
                        pinned,
                        event,
                        binding,
                        profile: profile.cache,
                        request,
                        expected: Box::new(snapshot.clone()),
                    }))
                }))
            }
        };
        Ok(Report {
            confirmed_profile,
            sources: selection.sources,
            profile_warning: profile.warning,
            outcome,
        })
    }
}

#[must_use]
pub struct Review {
    pinned: Option<AccountId>,
    event: VerifiedInvitation,
    binding: Option<Binding>,
    profile: Option<CachedProfile>,
    request: Request,
    expected: Box<Snapshot>,
}

impl Review {
    pub(crate) fn decision(self: Box<Self>) -> Result<Decision> {
        let (action, restored) = self.expected.assess(&self.event)?;
        let account = self.account();
        let mut devices = Vec::new();
        for peer in self.event.peers().iter().chain(self.event.revoked()) {
            let grant = self.expected.owner(peer);
            let permission = if self.event.revoked().contains(peer) {
                if self
                    .expected
                    .approval(account)
                    .is_some_and(|prior| prior.active().contains(peer))
                {
                    Permission::Lose
                } else {
                    Permission::Withdrawn
                }
            } else if grant.is_some() {
                if matches!(action, ApprovalAction::Link(_)) {
                    Permission::Convert
                } else {
                    Permission::Keep
                }
            } else if restored.contains(peer) {
                Permission::Restore
            } else {
                Permission::Gain
            };
            // A withdrawn endpoint can now belong to an unrelated contact.
            // Never expose that contact's grant as one of this account's.
            let label = match (permission, grant) {
                (Permission::Keep | Permission::Lose | Permission::Convert, Some(grant)) => {
                    format!("Device #{}", grant.id.get())
                }
                _ => {
                    use sha2::{Digest, Sha256};
                    let digest = Sha256::digest(peer.as_str().as_bytes());
                    format!("Device {}", data_encoding::HEXLOWER.encode(&digest[..6]))
                }
            };
            ensure!(
                !devices.iter().any(|d: &ReviewedDevice| d.label == label),
                "ambiguous device labels"
            );
            devices.push(ReviewedDevice {
                label,
                primary: peer == self.event.primary(),
                permission,
            });
        }
        let preview = ApprovalPreview {
            account,
            name: self.name().map(str::to_owned),
            public_name: self
                .profile
                .as_ref()
                .and_then(|profile| profile.metadata().preferred_name())
                .cloned(),
            revision: self.event.revision(),
            expires_at: self.event.expires_at(),
            action,
            devices,
        };
        Ok(Decision {
            review: self,
            preview,
        })
    }

    pub fn account(&self) -> AccountId {
        self.event.account()
    }
    pub fn name(&self) -> Option<&str> {
        self.binding.as_ref().map(|b| b.name.as_str())
    }
    pub fn roster(&self) -> String {
        self.event.json()
    }

    fn validate(&self, book: &ContactBook, expected: AccountId) -> Result<()> {
        self.request.check(book)?;
        ensure!(self.account() == expected, "reviewed account mismatch");
        ensure!(
            book.current()? == self.expected.as_ref()
                && account::reopen(&book.lock)?.load()? == *self.expected,
            "discovery review is stale"
        );
        self.event.check_window(Timestamp::now())
    }

    /// Binding alone requires an existing approved contact. Only an explicit
    /// approval decision can create or restore endpoint permissions.
    pub fn bind(self, book: &mut ContactBook, id: ContactId, expected: AccountId) -> Result<()> {
        self.validate(book, expected)?;
        let binding = self.binding.context("review contains no verified name")?;
        book.offline(|db, snapshot| db.set_binding(snapshot, id, Some(&binding)))
    }
}

/// Dropping this value cancels the proposed grant changes. No caller can
/// replace its event, destination consent, grant instances or address proof.
#[must_use]
pub(crate) struct Decision {
    review: Box<Review>,
    preview: ApprovalPreview,
}

impl Decision {
    pub(crate) fn preview(&self) -> &ApprovalPreview {
        &self.preview
    }

    pub(crate) fn commit(
        self,
        book: &mut ContactBook,
        action: ApprovalAction,
        key: KeyConfirmation,
    ) -> Result<Option<anyhow::Error>, WriteFailure> {
        self.commit_at(book, action, key, Timestamp::now)
    }

    fn commit_at(
        self,
        book: &mut ContactBook,
        action: ApprovalAction,
        key: KeyConfirmation,
        now: impl Fn() -> Timestamp,
    ) -> Result<Option<anyhow::Error>, WriteFailure> {
        let review = *self.review;
        review
            .request
            .check(book)
            .map_err(WriteFailure::Unchanged)?;
        book.write(|db, current| {
            ensure!(
                self.preview.action == action && current == review.expected.as_ref(),
                ApprovalRefusal::Stale
            );
            let expected = match (review.pinned, key) {
                (Some(account), KeyConfirmation::Pinned)
                | (None, KeyConfirmation::Compared(account)) => account,
                _ => bail!(ApprovalRefusal::Stale),
            };
            let confirmed = VerifiedInvitation::parse(&review.event.json())?
                .confirm(expected, now())
                .context(ApprovalRefusal::Stale)?;
            match action {
                ApprovalAction::Link(id) => {
                    let conversion = Conversion::review(*review.expected, confirmed, now())?;
                    ensure!(conversion.grant().contact == id, ApprovalRefusal::Stale);
                    db.convert(
                        conversion,
                        review.binding.as_ref(),
                        review.profile.as_ref(),
                        now,
                    )
                }
                ApprovalAction::Add
                | ApprovalAction::Update(_)
                | ApprovalAction::AlreadyAdded(_) => db.accept_reviewed(
                    current,
                    confirmed,
                    action,
                    review.binding.as_ref(),
                    review.profile.as_ref(),
                    now,
                ),
            }
        })
    }
}

#[cfg(test)]
mod tests;
