//! Preview has no network effects. Running a search owns no database or
//! contact-book borrow. Only the current request can finish or consume a
//! review. Applying results writes signed evidence before exposing a review.
//! Address bindings are historical associations, not persistent badges.

use crate::{
    application::contacts::ContactBook,
    domain::{
        contact::ContactId,
        identity::AccountId,
        nostr::{Relay, RelayHint, SearchRelays},
        profile::PublicProfile,
    },
    invitation::VerifiedInvitation,
    network::{
        discovery::{self, DEADLINE, Observations, Profile, Source},
        nip05::Identifier,
    },
    storage::{
        account,
        sqlite::{Snapshot, evidence::Binding},
    },
};
use anyhow::{Context, Result, bail, ensure};
use nostr::types::Timestamp;
use std::future::Future;
use tokio::{sync::watch, time::Instant};

enum Target {
    Public(PublicProfile),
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
}

fn policy(book: &ContactBook) -> Result<SearchRelays> {
    Ok(book
        .lock
        .settings(book.profile)?
        .inspect()?
        .1
        .nostr()
        .search())
}

impl Request {
    fn check(&self, book: &ContactBook) -> Result<()> {
        ensure!(
            self.cancelled.same_channel(&book.lookup.subscribe())
                && !self.cancelled.has_changed()?,
            "obsolete discovery request"
        );
        ensure!(policy(book)? == self.configured, "search policy changed");
        Ok(())
    }
}

impl ContactBook {
    pub fn preview_search(&mut self, text: &str) -> Result<Search> {
        ensure!(
            !crate::domain::profile::has_secret_prefix(text),
            "expected a public identifier"
        );
        let target = if text.contains('@') {
            Target::Name(Identifier::parse(text)?)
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
        self.cancel_lookup();
        let configured = policy(self)?;
        Ok(Search {
            remaining: self.current()?.discovery.evidence.remaining(),
            target,
            relays: configured.clone(),
            request: Request {
                configured,
                cancelled: self.lookup.subscribe(),
            },
        })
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

impl Search {
    pub fn destinations(&self) -> &[Relay] {
        self.relays.relays()
    }
    pub fn hints(&self) -> &[RelayHint] {
        match &self.target {
            Target::Public(p) => p.hints(),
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

    async fn resolve<F: Future<Output = Result<AccountId>>>(
        self,
        expected: Option<AccountId>,
        resolve: impl FnOnce(Identifier) -> F,
    ) -> Result<Completion> {
        // A single current request owns this budget. A replacement cancels
        // the previous generation before it can apply any observations.
        let subscriptions = self.relays.relays().len()
            * if matches!(self.target, Target::Public(_)) {
                1
            } else {
                2
            };
        let needed = subscriptions * discovery::MAX_MESSAGES;
        ensure!(
            needed <= self.remaining,
            "discovery requires {needed} free evidence rows, only {} remain",
            self.remaining
        );
        let deadline = Instant::now() + DEADLINE;
        let mut cancel = self.request.cancelled.clone();
        let work = async {
            let name = match &self.target {
                Target::Public(_) => None,
                Target::Name(name) => Some(name),
                Target::Refresh(_, binding) => Some(&binding.name),
            };
            let account = match &self.target {
                Target::Public(profile) => profile.account(),
                _ => {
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
            let observations =
                discovery::collect(&self.relays, account, name.is_some(), deadline).await;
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
    pub sources: Vec<Source>,
    pub outcome: Outcome,
}

pub enum Outcome {
    Search(Result<Box<Review>>),
    Verified(ContactId),
    Unavailable(ContactId, anyhow::Error),
    Reassigned(ContactId),
}

impl Completion {
    pub fn apply(self, book: &mut ContactBook) -> Result<Report> {
        let Search {
            request, target, ..
        } = self.search;
        request.check(book)?;
        let current = book.current()?;
        let (name, refresh) = match target {
            Target::Public(_) => (None, None),
            Target::Name(name) => (Some(name), None),
            Target::Refresh(id, binding) => {
                ensure!(
                    current.discovery.evidence.bindings.get(&id) == Some(&binding),
                    "address association changed during refresh"
                );
                (Some(binding.name), Some(id))
            }
        };
        let (key, observations) = match self.reply {
            Reply::Collected(key, observations) => (key, observations),
            Reply::Unavailable(error) => {
                return Ok(Report {
                    sources: vec![],
                    outcome: Outcome::Unavailable(refresh.expect("refresh only"), error),
                });
            }
            Reply::Reassigned => {
                let id = refresh.expect("refresh only");
                book.offline(|db, snapshot| db.set_binding(snapshot, id, None))?;
                return Ok(Report {
                    sources: vec![],
                    outcome: Outcome::Reassigned(id),
                });
            }
        };
        let local = current.approval(key).map(|a| a.verified());
        let history = current
            .discovery
            .evidence
            .history
            .get(&key)
            .map_or(&[][..], Vec::as_slice);
        let selection = observations.select(local, history, name.as_ref(), Timestamp::now())?;
        book.offline(|db, snapshot| db.remember(snapshot, key, &selection.barriers))?;
        let binding = name
            .map(|name| -> Result<Binding> {
                let Profile::Matching(proof) = selection.profile? else {
                    bail!("missing signed profile")
                };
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
                    if let Some(prior) = snapshot.approval(key)
                        && prior.verified().event().id == event.event().id
                    {
                        ensure!(
                            prior.active() == event.peers(),
                            "newer roster required after local removal"
                        );
                    }
                    Ok(Box::new(Review {
                        event,
                        binding,
                        request,
                        expected: Box::new(snapshot.clone()),
                    }))
                }))
            }
        };
        Ok(Report {
            sources: selection.sources,
            outcome,
        })
    }
}

#[must_use]
pub struct Review {
    event: VerifiedInvitation,
    binding: Option<Binding>,
    request: Request,
    expected: Box<Snapshot>,
}

impl Review {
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

    /// Only an existing independently approved contact can receive a name.
    /// No discovery operation can create or restore endpoint permissions.
    pub fn bind(self, book: &mut ContactBook, id: ContactId, expected: AccountId) -> Result<()> {
        self.validate(book, expected)?;
        let binding = self.binding.context("review contains no verified name")?;
        book.offline(|db, snapshot| db.set_binding(snapshot, id, Some(&binding)))
    }
}

#[cfg(test)]
mod tests;
