//! An authentic envelope is evidence even when its signed body is unusable.
//! Only a matching complete subscription can supply a winner. Retain the
//! latest competing IDs and sufficient valid predecessors to enforce every
//! known withdrawal until one successor accounts for them all.

use super::{
    Filter, IDENTIFIER, IndexResults, KIND, MAX_BYTES, Observations, Profile, Source, SourceStatus,
    Subscription,
};
use crate::{
    domain::identity::AccountId, invitation::VerifiedInvitation, network::nip05::Identifier,
};
use anyhow::{Context, Result, anyhow, ensure};
use nostr::{
    event::{Event, EventId, Kind},
    types::Timestamp,
};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
#[error("invalid relay event signature or ID")]
pub(crate) struct InvalidSignature;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Evidence(Arc<Event>);

impl Evidence {
    pub(super) fn authenticate(filter: Filter<'_>, event: Event) -> Result<Self> {
        let account = AccountId::from_public_key(event.pubkey)?;
        let kind = filter.kind();
        ensure!(
            event.kind == kind
                && !matches!(filter, Filter::Author(expected, _) if expected != account),
            "unexpected event kind or author"
        );
        ensure!(
            kind == Kind::Metadata
                || (kind == KIND
                    && event.tags.iter().any(|tag| {
                        matches!(tag.as_slice(), [name,value,..] if name=="d" && value==IDENTIFIER)
                    })),
            "unrelated event address"
        );
        event.verify().context(InvalidSignature)?;
        Ok(Self(Arc::new(event)))
    }

    pub(crate) fn parse(account: AccountId, json: &str) -> Result<Self> {
        ensure!(
            json.len() <= MAX_BYTES,
            "discovery evidence exceeds {MAX_BYTES} bytes"
        );
        let event: Event =
            serde_json::from_str(json).map_err(|_| anyhow!("malformed discovery evidence"))?;
        let verified = Self::authenticate(Filter::Author(account, event.kind), event)?;
        ensure!(verified.json() == json, "noncanonical discovery evidence");
        Ok(verified)
    }
    pub(crate) fn json(&self) -> String {
        serde_json::to_string(self.event()).expect("serializable Nostr event")
    }
    pub(crate) fn event(&self) -> &Event {
        &self.0
    }
    pub(crate) fn check_binding(&self, name: &Identifier) -> Result<()> {
        ensure!(
            self.0.kind == Kind::Metadata,
            "binding requires a signed profile"
        );
        profile(std::slice::from_ref(self), name.as_str(), self.0.created_at)?;
        Ok(())
    }
}

/// Only fixed, public reasons may cross into the interactive report.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SelectionFailure {
    #[error("latest roster lacks matching EOSE")]
    IncompleteRoster,
    #[error("latest signed profile lacks matching EOSE")]
    IncompleteProfile,
    #[error("conflicting signed events at the same revision")]
    Conflict,
    #[error("no signed Rathole roster on selected relays")]
    Missing,
}

pub(crate) struct Selection {
    pub roster: Result<VerifiedInvitation>,
    pub profile: Result<Option<Evidence>>,
    pub barriers: Vec<Evidence>,
    pub sources: Vec<Source>,
}

struct Merged {
    rosters: Vec<Evidence>,
    profiles: Vec<Evidence>,
    complete: HashSet<EventId>,
    sources: Vec<Source>,
}

pub(crate) struct ProfileSelection {
    pub latest: Result<Option<Evidence>>,
    pub barriers: Vec<Evidence>,
    pub sources: Vec<Source>,
}

struct Received {
    unique: BTreeMap<(Timestamp, EventId), Evidence>,
    complete: HashSet<EventId>,
    sources: Vec<Source>,
}

fn received(subscriptions: Vec<Subscription>) -> Received {
    let mut unique = BTreeMap::new();
    let mut complete = HashSet::new();
    let mut sources = Vec::new();
    for subscription in subscriptions {
        let source = subscription.source;
        for event in subscription.events {
            if source.status == SourceStatus::Complete {
                complete.insert(event.0.id);
            }
            unique.insert((event.0.created_at, event.0.id), event);
        }
        sources.push(source);
    }
    Received {
        unique,
        complete,
        sources,
    }
}

/// Interrupted streams can disqualify an older event, but cannot supply a
/// winner alone. Exclude only the affected author, never unrelated namesakes.
pub(super) fn index_results(subscriptions: Vec<Subscription>, now: Timestamp) -> IndexResults {
    let Received {
        unique,
        complete,
        sources,
    } = received(subscriptions);
    let mut authors = BTreeMap::new();
    for event in unique.into_values() {
        authors
            .entry(event.0.pubkey)
            .or_insert_with(Vec::new)
            .push(event);
    }
    let mut profiles = Vec::new();
    let mut rejected = 0;
    for (author, events) in authors {
        match confirmed_profile(&events, &complete) {
            Ok(Some(winner)) if winner.0.created_at <= now => {
                let account =
                    AccountId::from_public_key(author).expect("authenticated event author");
                profiles.push((account, winner));
            }
            Ok(None) => unreachable!("an index author has at least one event"),
            Ok(Some(_)) | Err(_) => rejected += 1,
        }
    }
    IndexResults {
        sources,
        profiles,
        rejected,
    }
}

impl Observations {
    fn merge(self, barriers: &[Evidence]) -> Result<Merged> {
        let Received {
            mut unique,
            complete,
            sources,
        } = received(self.subscriptions);
        for event in barriers {
            ensure!(
                AccountId::from_public_key(event.0.pubkey)? == self.account,
                "history belongs to another account"
            );
            unique.insert((event.0.created_at, event.0.id), event.clone());
        }
        let (rosters, profiles) = unique.into_values().partition(|e| e.0.kind == KIND);
        Ok(Merged {
            rosters,
            profiles,
            complete,
            sources,
        })
    }

    /// Keep every roster barrier intact on a profile-only read. An incomplete
    /// latest event is still a barrier for the next request.
    pub(crate) fn select_profiles(self, history: &[Evidence]) -> Result<ProfileSelection> {
        let Merged {
            rosters: mut barriers,
            profiles,
            complete,
            sources,
        } = self.merge(history)?;
        let latest = confirmed_profile(&profiles, &complete);
        // Storage safety is an application decision. The newest safe signed
        // predecessor must still be available if the winner cannot be kept.
        barriers.extend(profiles);
        Ok(ProfileSelection {
            latest,
            barriers,
            sources,
        })
    }

    pub(crate) fn select(
        self,
        local: Option<&VerifiedInvitation>,
        barriers: &[Evidence],
        now: Timestamp,
    ) -> Result<Selection> {
        ensure!(
            local.is_none_or(|v| v.account() == self.account),
            "local roster belongs to another account"
        );
        let Merged {
            rosters,
            profiles,
            complete,
            sources,
        } = self.merge(barriers)?;
        let mut barriers = Vec::new();
        let roster = select_roster(&rosters, local, now, &mut barriers).and_then(|winner| {
            ensure!(
                complete.contains(&winner.event().id),
                SelectionFailure::IncompleteRoster
            );
            Ok(winner)
        });
        let profile = confirmed_profile(&profiles, &complete);
        barriers.extend(profiles);
        Ok(Selection {
            roster,
            profile,
            barriers,
            sources,
        })
    }
}

fn confirmed_profile(
    profiles: &[Evidence],
    complete: &HashSet<EventId>,
) -> Result<Option<Evidence>> {
    let winner = latest(profiles)?;
    if let Some(event) = winner {
        ensure!(
            complete.contains(&event.0.id),
            SelectionFailure::IncompleteProfile
        );
    }
    Ok(winner.cloned())
}

fn latest(events: &[Evidence]) -> Result<Option<&Evidence>> {
    let Some(last) = events.iter().max_by_key(|e| e.0.created_at) else {
        return Ok(None);
    };
    ensure!(
        !events
            .iter()
            .any(|e| e.0.created_at == last.0.created_at && e.0.id != last.0.id),
        SelectionFailure::Conflict
    );
    Ok(Some(last))
}

pub(super) fn profile(events: &[Evidence], name: &str, now: Timestamp) -> Result<Profile> {
    #[derive(Deserialize)]
    struct Metadata {
        nip05: String,
    }
    let Some(latest) = latest(events)? else {
        return Ok(Profile::Missing);
    };
    ensure!(latest.0.created_at <= now, "future signed profile");
    ensure!(
        latest.0.content.trim_start().starts_with('{'),
        "signed profile must be a JSON object"
    );
    let metadata: Metadata = serde_json::from_str(&latest.0.content)
        .map_err(|_| anyhow!("invalid profile or missing nip05 identifier"))?;
    ensure!(
        metadata.nip05 == name,
        "signed profile lists a different nip05 identifier"
    );
    Ok(Profile::Matching(latest.clone()))
}

pub(super) fn roster(
    events: &[Evidence],
    local: Option<&VerifiedInvitation>,
    now: Timestamp,
) -> Result<VerifiedInvitation> {
    select_roster(events, local, now, &mut Vec::new())
}

fn select_roster(
    events: &[Evidence],
    local: Option<&VerifiedInvitation>,
    now: Timestamp,
    barriers: &mut Vec<Evidence>,
) -> Result<VerifiedInvitation> {
    let Some(timestamp) = events.iter().map(|e| e.0.created_at).max() else {
        anyhow::bail!(SelectionFailure::Missing)
    };
    let mut previous = Vec::<(&Evidence, VerifiedInvitation)>::new();
    let mut sorted = events.iter().collect::<Vec<_>>();
    sorted.sort_by_key(|e| e.0.created_at);
    let mut candidate = None;
    for event in sorted {
        let parsed = VerifiedInvitation::parse(&event.json());
        if event.0.created_at == timestamp {
            barriers.push(event.clone());
            candidate = Some(parsed);
        } else if let Ok(valid) = parsed {
            // A dominated predecessor adds no constraints for later revisions.
            previous.retain(|(_, prior)| valid.ensure_successor(prior).is_err());
            previous.push((event, valid));
        }
    }
    let result = (|| {
        latest(events)?;
        let winner = candidate.expect("nonempty observations have a maximum")?;
        if let Some(local) = local
            && local.event().id != winner.event().id
        {
            winner.ensure_successor(local)?;
        }
        for (_, prior) in &previous {
            winner.ensure_successor(prior)?;
        }
        winner.check_window(now)?;
        Ok(winner)
    })();
    if result.is_err() {
        barriers.extend(previous.into_iter().map(|(event, _)| event.clone()));
    }
    result
}
