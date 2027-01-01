//! A name check discloses one pinned author to the reviewed search operators.
//! Detached reads have no mutation authority. The session consumes only the
//! current request, then the book rechecks grants and policy before one edit.
use crate::{
    application::contacts::ContactBook,
    domain::{
        contact::{ContactId, ContactKind, GrantId},
        friend::RefreshResult,
        identity::AccountId,
        nostr::{NostrPolicy, Relay},
    },
    network::discovery::{
        MAX_MESSAGES, Observations, Source, SourceStatus, collect_profiles, evidence::Evidence,
    },
    storage::sqlite::{Snapshot, profiles::refresh::RefreshCheck},
};
use anyhow::{Result, ensure};
use nostr::types::Timestamp;
use std::time::Duration;

const DAY: Duration = Duration::from_secs(24 * 3600);
const RETRY: Duration = Duration::from_secs(3600);

pub(super) fn confirmed(now: Timestamp) -> Result<RefreshCheck> {
    RefreshCheck::new(RefreshResult::Success, now + DAY)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scope {
    Manual,
    Daily,
}

#[derive(Eq, PartialEq)]
pub(crate) struct Request {
    contact: ContactId,
    account: AccountId,
    grants: Vec<GrantId>,
    scope: Scope,
    relays: Vec<Relay>,
}

pub(crate) struct Completion {
    request: Request,
    reply: Reply,
}

enum Reply {
    Capacity,
    Collected(Observations),
}

pub(crate) struct Report {
    pub result: RefreshResult,
    pub sources: Vec<Source>,
    pub warning: Option<&'static str>,
}

impl Request {
    pub(crate) fn new(
        snapshot: &Snapshot,
        policy: &NostrPolicy,
        contact: ContactId,
        account: AccountId,
        scope: Scope,
    ) -> Result<Self> {
        ensure!(
            account != snapshot.local.account()
                && snapshot
                    .contact(contact)
                    .is_some_and(|c| c.kind == ContactKind::Verified(account)),
            "name check requires the pinned friend account"
        );
        let grants: Vec<_> = snapshot
            .grants()
            .filter_map(|(_, g)| (g.contact == contact).then_some(g.id))
            .collect();
        ensure!(!grants.is_empty(), "name check requires an active friend");
        let search = policy.search();
        let relays: Vec<_> = match scope {
            Scope::Manual => search.relays().to_vec(),
            Scope::Daily => snapshot.profiles.refresh_relays().iter().cloned().collect(),
        };
        ensure!(
            !relays.is_empty() && relays.iter().all(|r| search.relays().contains(r)),
            "no eligible name check destinations"
        );
        Ok(Self {
            contact,
            account,
            grants,
            scope,
            relays,
        })
    }

    pub(crate) fn relays(&self) -> &[Relay] {
        &self.relays
    }

    fn verify(&self, snapshot: &Snapshot, policy: &NostrPolicy) -> Result<()> {
        ensure!(
            Self::new(snapshot, policy, self.contact, self.account, self.scope)? == *self,
            "name check superseded"
        );
        Ok(())
    }

    pub(crate) fn dispatch(
        self,
        snapshot: &Snapshot,
        policy: &NostrPolicy,
    ) -> Result<impl Future<Output = Completion> + use<>> {
        self.verify(snapshot, policy)?;
        let fits = self.relays.len() * MAX_MESSAGES <= snapshot.discovery.evidence.remaining();
        Ok(async move {
            let reply = if fits {
                Reply::Collected(collect_profiles(&self.relays, self.account).await)
            } else {
                Reply::Capacity
            };
            Completion {
                request: self,
                reply,
            }
        })
    }
}

impl Completion {
    pub(crate) fn contact(&self) -> ContactId {
        self.request.contact
    }

    pub(crate) fn apply(
        self,
        book: &mut ContactBook,
        policy: &NostrPolicy,
        now: Timestamp,
    ) -> Result<Report> {
        let snapshot = book.current()?;
        self.request.verify(snapshot, policy)?;
        let Request {
            contact,
            account,
            scope,
            ..
        } = self.request;
        let prior = snapshot.profiles.check(contact).copied();
        let enabled = !snapshot.profiles.refresh_relays().is_empty();
        let schedule = |result| -> Result<_> {
            let delay = if result == RefreshResult::Failure
                && !prior.is_some_and(|c| c.result == RefreshResult::Failure)
            {
                RETRY
            } else {
                DAY
            };
            RefreshCheck::new(result, now + delay)
        };
        let Reply::Collected(observations) = self.reply else {
            if scope == Scope::Daily {
                let check = schedule(RefreshResult::Failure)?;
                book.offline(|db, expected| db.record_refresh(expected, contact, check))?;
            }
            return Ok(Report {
                result: RefreshResult::Failure,
                sources: vec![],
                warning: Some("Insufficient evidence space. No relays contacted."),
            });
        };

        // The SQLite writer replaces the whole account, including all roster
        // barriers. A failed or empty subscription must not erase them.
        let state = &snapshot.discovery.evidence;
        let mut history = state.history.get(&account).cloned().unwrap_or_default();
        if let Some(binding) = state.bindings.get(&contact) {
            history.push(binding.proof.clone());
        }
        if let Some(cached) = snapshot.profiles.cached(account) {
            history.push(Evidence::parse(account, cached.metadata().json())?);
        }
        let mut selection = observations.select_profiles(&history)?;
        let profile =
            book.friend_profile(account, &mut selection.barriers, selection.latest, now)?;
        let result = if profile.cache.is_some() {
            RefreshResult::Success
        } else if selection
            .sources
            .iter()
            .all(|source| source.status == SourceStatus::Empty)
        {
            RefreshResult::Empty
        } else {
            RefreshResult::Failure
        };
        let check = if enabled && result == RefreshResult::Success {
            Some((contact, confirmed(now)?))
        } else if scope == Scope::Daily {
            Some((contact, schedule(result)?))
        } else {
            None
        };
        book.offline(|db, expected| {
            db.remember_with_profile(
                expected,
                account,
                &selection.barriers,
                profile.cache.as_ref(),
                check,
            )
        })?;
        Ok(Report {
            result,
            sources: selection.sources,
            warning: profile.warning.filter(|_| result == RefreshResult::Failure),
        })
    }
}
