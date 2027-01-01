//! The session alone can commit a checked request. Keep the signed inputs
//! stable through preparation and approval while unrelated relay receipts
//! and chat activity continue.

use super::{
    ContactBook, Kind, NostrPolicy, Relay, Role, Snapshot, VerifiedInvitation, check_owner, policy,
    selected,
};
use crate::{
    application::{discovery::metadata, invitations},
    domain::{
        account_profile::{
            DevicePreview, PublicationChoice, PublicationPreview, PublicationTargets,
        },
        contact::Alias,
    },
    invitation::Change,
    network::discovery::evidence::Evidence,
    storage::sqlite::{LocalIdentity, profiles::metadata::Metadata},
};
#[cfg(test)]
use crate::{domain::account_profile::Retry, storage::account};
use anyhow::{Result, ensure};
use nostr::types::Timestamp;
use tokio::sync::watch;

#[derive(Clone, PartialEq, Eq)]
struct OwnerState {
    local: LocalIdentity,
    cached: Option<Metadata>,
    history: Vec<Evidence>,
    approved: Option<String>,
}

impl OwnerState {
    fn read(snapshot: &Snapshot) -> Self {
        let account = snapshot.local.account();
        Self {
            local: snapshot.local.clone(),
            approved: snapshot
                .discovery
                .publication(Kind::Metadata)
                .map(|p| p.event_json().to_owned()),
            cached: snapshot
                .profiles
                .cached(account)
                .map(|p| p.metadata().clone()),
            history: snapshot
                .discovery
                .evidence
                .history
                .get(&account)
                .cloned()
                .unwrap_or_default(),
        }
    }

    fn verify(&self, snapshot: &Snapshot) -> Result<()> {
        ensure!(
            *self == Self::read(snapshot),
            "owner or signed profile changed during publication"
        );
        Ok(())
    }
}

type Devices = (VerifiedInvitation, PublicationTargets);
type Name<T> = (T, Alias, PublicationTargets);

#[must_use = "discarding this review does not grant consent"]
pub(in crate::application) struct Review {
    cancelled: watch::Receiver<()>,
    prior: OwnerState,
    devices: Option<Devices>,
    name: Option<Name<metadata::Prepared>>,
    sources: Vec<Relay>,
}

impl Review {
    pub(in crate::application) fn choice(&self) -> PublicationChoice {
        PublicationChoice {
            devices: self.devices.as_ref().map(|(_, targets)| targets.clone()),
            name: self
                .name
                .as_ref()
                .map(|(_, name, targets)| (name.clone(), targets.clone())),
        }
    }

    pub(in crate::application) fn preview(&self) -> PublicationPreview {
        PublicationPreview {
            npub: self.prior.local.account().npub(),
            choice: self.choice(),
            devices: self.devices.as_ref().map(|(event, _)| DevicePreview {
                active: event.peers().len(),
                withdrawn: event.revoked().len(),
                revision: event.revision(),
                expires_at: event.expires_at(),
            }),
            metadata: self
                .name
                .as_ref()
                .map(|(prepared, _, _)| prepared.preview.clone()),
        }
    }

    fn commit(self, book: &mut ContactBook, now: Timestamp) -> Result<()> {
        self.prior.verify(book.current()?)?;
        ensure!(
            self.cancelled.same_channel(&book.publications.subscribe())
                && !self.cancelled.has_changed()?,
            "obsolete publication review"
        );
        let settings = policy(&book.lock, book.profile)?;
        validate(&self.choice(), &settings, &self.sources)?;
        if self.devices.is_some() {
            book.cancel_kind(Kind::Roster);
        }
        if self.name.is_some() {
            book.cancel_kind(Kind::Metadata);
        }
        book.offline(|db, expected| {
            db.approve_review(
                expected,
                self.devices
                    .as_ref()
                    .map(|(event, targets)| (event, targets)),
                self.name
                    .as_ref()
                    .map(|(prepared, _, targets)| (&prepared.metadata, targets)),
                now,
            )
        })
    }
}

fn validate(choice: &PublicationChoice, settings: &NostrPolicy, sources: &[Relay]) -> Result<()> {
    ensure!(
        choice.name.is_some() || choice.devices.is_some(),
        "select a name or device list"
    );
    if let Some((_, targets)) = &choice.name {
        selected(settings, &targets.relays)?;
    }
    if let Some(targets) = &choice.devices {
        selected(settings, &targets.relays)?;
    }
    ensure!(
        choice.sources(settings.search().relays()) == sources,
        "profile sources changed"
    );
    Ok(())
}

pub(in crate::application) enum OwnerRequest {
    Prepare(PublicationChoice, Vec<Relay>),
    Approve(Box<Review>),
}

pub(in crate::application) struct CheckedRequest {
    prior: OwnerState,
    decision: Decision,
}

enum Decision {
    Prepared(Box<PreparedSelection>),
    Approved(Box<Review>),
    WithdrawName,
}

struct PreparedSelection {
    evidence: Option<Vec<Evidence>>,
    signed: Result<SignedSelection>,
    sources: Vec<Relay>,
}

struct SignedSelection {
    devices: Option<Devices>,
    name: Option<Name<metadata::Prepared>>,
}

impl OwnerRequest {
    pub(in crate::application) fn check(
        self,
        book: &ContactBook,
    ) -> impl Future<Output = Result<CheckedRequest>> + use<> {
        let lock = book.lock.clone();
        let profile = book.profile;
        let prior = book.current().map(OwnerState::read);
        async move {
            let prior = prior?;
            let decision = match self {
                Self::Prepare(choice, sources) => {
                    validate(&choice, &policy(&lock, profile)?, &sources)?;
                    let (evidence, candidate) = match choice.name {
                        Some((name, targets)) => {
                            let snapshot =
                                check_owner(lock.clone(), profile, |_, snapshot| Ok(snapshot))
                                    .await?;
                            prior.verify(&snapshot)?;
                            let metadata::Preflight::Checked(preparation) =
                                metadata::prepare(&snapshot, &sources, &name).await?
                            else {
                                return Ok(CheckedRequest {
                                    prior,
                                    decision: Decision::WithdrawName,
                                });
                            };
                            (
                                Some(preparation.evidence),
                                preparation.result.map(|event| Some((event, name, targets))),
                            )
                        }
                        None => (None, Ok(None)),
                    };
                    let signed = match candidate {
                        Err(error) => Err(error),
                        Ok(candidate) => {
                            let expected = prior.clone();
                            check_owner(lock, profile, move |identity, snapshot| {
                                expected.verify(&snapshot)?;
                                let name = match candidate {
                                    Some((event, name, targets)) => {
                                        Some((event.sign(&identity)?, name, targets))
                                    }
                                    None => None,
                                };
                                let devices = match choice.devices {
                                    Some(targets) => {
                                        let (_, event) = invitations::prepare(
                                            identity,
                                            Change::Renew,
                                            Timestamp::now(),
                                        )?;
                                        Some((event, targets))
                                    }
                                    None => None,
                                };
                                Ok(SignedSelection { devices, name })
                            })
                            .await
                        }
                    };
                    Decision::Prepared(Box::new(PreparedSelection {
                        evidence,
                        signed,
                        sources,
                    }))
                }
                Self::Approve(review) => {
                    let review = check_owner(lock, profile, move |identity, snapshot| {
                        identity.authority.signer()?;
                        review.prior.verify(&snapshot)?;
                        Ok(review)
                    })
                    .await?;
                    Decision::Approved(review)
                }
            };
            Ok(CheckedRequest { prior, decision })
        }
    }
}

impl CheckedRequest {
    pub(in crate::application) fn commit(self, book: &mut ContactBook) -> Result<Option<Review>> {
        self.prior.verify(book.current()?)?;
        match self.decision {
            Decision::WithdrawName => {
                book.stop_publication(Kind::Metadata)?;
                anyhow::bail!(metadata::UNSAFE)
            }
            Decision::Prepared(selection) => {
                let PreparedSelection {
                    evidence,
                    signed,
                    sources,
                } = *selection;
                if let Some(evidence) = evidence {
                    book.remember_history(self.prior.local.account(), &evidence, None)?;
                }
                let SignedSelection { devices, name } = signed?;
                book.commit_review(devices, name, sources, Timestamp::now())
                    .map(Some)
            }
            Decision::Approved(review) => {
                review.commit(book, Timestamp::now())?;
                Ok(None)
            }
        }
    }
}

impl ContactBook {
    pub(in crate::application::discovery) fn remember_history(
        &mut self,
        account: crate::domain::identity::AccountId,
        evidence: &[Evidence],
        profile: Option<(
            crate::domain::contact::ContactId,
            &crate::storage::sqlite::profiles::CachedProfile,
        )>,
    ) -> Result<()> {
        if self.current()?.supersedes_publication(account, evidence)? {
            self.cancel_kind(Kind::Metadata);
        }
        self.offline(|db, expected| {
            let check = match profile {
                Some((id, cache)) if !expected.profiles.refresh_relays().is_empty() => {
                    Some((id, super::super::refresh::confirmed(cache.fetched_at())?))
                }
                _ => None,
            };
            db.remember_with_profile(
                expected,
                account,
                evidence,
                profile.map(|(_, cache)| cache),
                check,
            )
        })
    }

    fn commit_review(
        &mut self,
        devices: Option<Devices>,
        name: Option<Name<metadata::Prepared>>,
        sources: Vec<Relay>,
        now: Timestamp,
    ) -> Result<Review> {
        let settings = self.reconcile_publication()?;
        if let Some((event, targets)) = &devices {
            selected(&settings, &targets.relays)?;
            event.check_window(now)?;
            let prior = &self.current()?.local;
            if !matches!(prior.role(), Role::Owner(Some(json)) if *json == event.json()) {
                self.cancel_kind(Kind::Roster);
                self.offline(|db, expected| {
                    ensure!(
                        &db.load()? == expected,
                        "profile changed before publication review"
                    );
                    db.save_roster(&expected.local, event)?;
                    db.load()
                })?;
            }
        }
        self.publications.send_replace(());
        let review = Review {
            cancelled: self.publications.subscribe(),
            prior: OwnerState::read(self.current()?),
            name,
            devices,
            sources,
        };
        validate(&review.choice(), &settings, &review.sources)?;
        Ok(review)
    }
}

#[cfg(test)]
impl ContactBook {
    pub(in crate::application) fn review_publication(
        &mut self,
        relays: Vec<Relay>,
        retry: Retry,
    ) -> Result<Review> {
        self.review_at(relays, retry, Timestamp::now())
    }

    pub(super) fn review_at(
        &mut self,
        relays: Vec<Relay>,
        retry: Retry,
        now: Timestamp,
    ) -> Result<Review> {
        let (identity, _) = account::bootstrap(self.profile, &self.lock)?;
        let (prior, event) = invitations::prepare(identity, Change::Renew, now)?;
        ensure!(prior == self.current()?.local, "owner changed");
        self.commit_review(
            Some((event, PublicationTargets { relays, retry })),
            None,
            vec![],
            now,
        )
    }
}

#[cfg(test)]
impl Review {
    pub(in crate::application) fn signed_event(&self) -> String {
        self.devices.as_ref().expect("device review").0.json()
    }
    pub(in crate::application) fn approve(self, book: &mut ContactBook) -> Result<()> {
        self.approve_at(book, Timestamp::now())
    }
    pub(super) fn approve_at(self, book: &mut ContactBook, now: Timestamp) -> Result<()> {
        let (identity, _) = account::bootstrap(book.profile, &book.lock)?;
        identity.authority.signer()?;
        drop(identity);
        self.commit(book, now)
    }
}
