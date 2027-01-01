//! Owner-only profile preparation. A read may invalidate an older profile
//! even when it cannot supply a replacement. The session persists those
//! barriers before presenting a review or reporting refusal.

use std::{collections::BTreeMap, io::Write, time::Duration};

use anyhow::{Context, Result, ensure};
use nostr::{
    event::{EventBuilder, FinalizeEvent, Kind},
    types::Timestamp,
};
use serde_json::value::{RawValue, to_raw_value};

use crate::{
    domain::{
        account_profile::{Kind as PublicationKind, MetadataPreview},
        contact::Alias,
        identity::AccountId,
        nostr::{MAX_RELAYS, Relay},
        profile::public_name,
    },
    network::discovery::{
        MAX_MESSAGES, Source, SourceStatus, collect_profiles,
        evidence::{Evidence, ProfileSelection, SelectionFailure},
    },
    storage::{
        account::Identity,
        sqlite::{
            Repository, Role, Snapshot,
            profiles::{CachedProfile, metadata::Metadata},
        },
    },
};

#[derive(thiserror::Error, Debug)]
#[error("{0}")]
pub(in crate::application) struct Refusal(pub &'static str);

pub(super) const UNSAFE: Refusal = Refusal("Unsafe signed profile content.");

/// Never put a body that failed the storage check on a path to persistence.
/// A superseding signature still requires cancellation and durable withdrawal.
pub(super) enum Preflight<T> {
    Checked(T),
    Withdraw,
}

pub(super) struct Preparation {
    pub evidence: Vec<Evidence>,
    pub result: Result<Candidate>,
}

pub(super) struct Prepared {
    pub metadata: Metadata,
    pub preview: MetadataPreview,
}

pub(super) enum Candidate {
    Replace {
        account: AccountId,
        builder: EventBuilder,
        preview: MetadataPreview,
    },
    Replay(Prepared),
}

impl Candidate {
    /// Only acquire signing authority once all sockets and timestamp waits
    /// have finished. A retry already has a signature and must keep it.
    pub(super) fn sign(self, identity: &Identity) -> Result<Prepared> {
        let signer = identity.authority.signer()?;
        let account = match &self {
            Self::Replay(prior) => prior.metadata.account(),
            Self::Replace { account, .. } => *account,
        };
        ensure!(account == identity.account_id, "profile signer changed");
        match self {
            Self::Replay(prior) => Ok(prior),
            Self::Replace {
                builder, preview, ..
            } => {
                let event = builder.finalize(signer)?;
                let metadata = Metadata::parse(account, &serde_json::to_string(&event)?).context(
                    Refusal("Updated profile is unsafe or exceeds the size limit."),
                )?;
                Ok(Prepared { metadata, preview })
            }
        }
    }
}

async fn read(snapshot: &Snapshot, sources: &[Relay]) -> Result<Preflight<ProfileSelection>> {
    let account = snapshot.local.account();
    ensure!(
        matches!(snapshot.local.role(), Role::Owner(_)),
        Refusal("Only the primary can prepare a public name.")
    );
    ensure!(
        (1..=MAX_RELAYS).contains(&sources.len())
            && sources
                .iter()
                .enumerate()
                .all(|(index, source)| !sources[..index].contains(source)),
        Refusal("Check the selected profile sources.")
    );
    let evidence = &snapshot.discovery.evidence;
    ensure!(
        sources.len() * MAX_MESSAGES <= evidence.remaining(),
        Refusal("Insufficient space for profile evidence.")
    );
    let mut history = evidence.history.get(&account).cloned().unwrap_or_default();
    if let Some(cached) = snapshot.profiles.cached(account) {
        history.push(Evidence::parse(account, cached.metadata().json())?);
    }
    if let Some(approved) = snapshot.discovery.publication(PublicationKind::Metadata) {
        history.push(Evidence::parse(account, approved.event_json())?);
    }
    let mut selection = collect_profiles(sources, account)
        .await
        .select_profiles(&history)?;
    super::friend_profile::retain_latest_profiles(&mut selection.barriers);
    if let Preflight::Withdraw = check_history(snapshot, &selection.barriers)? {
        return Ok(Preflight::Withdraw);
    }
    Ok(Preflight::Checked(selection))
}

pub(super) fn check_history(snapshot: &Snapshot, history: &[Evidence]) -> Result<Preflight<()>> {
    for proof in history {
        if proof.event().kind == Kind::Metadata
            && let Err(error) = Metadata::check_evidence(proof)
        {
            if snapshot.supersedes_publication(snapshot.local.account(), history)? {
                return Ok(Preflight::Withdraw);
            }
            return Err(error.context(UNSAFE));
        }
    }
    Ok(Preflight::Checked(()))
}

/// A one-shot name command authorises only a minimal NIP-05 event. Even
/// authenticated extra fields or tags require separate interactive consent.
pub(super) async fn cli(
    repository: &mut Repository,
    identity: &Identity,
    relay: &Relay,
    mapping: super::Mapping,
) -> Result<Option<Evidence>> {
    let account = identity.account_id;
    ensure!(
        mapping.account == account,
        "domain mapping does not match local account"
    );
    let snapshot = repository.load()?;
    ensure!(
        account == snapshot.local.account(),
        "profile signer changed"
    );
    let content = serde_json::json!({"nip05": mapping.name.as_str()}).to_string();
    let Preflight::Checked(selection) = read(&snapshot, std::slice::from_ref(relay)).await? else {
        repository.revoke_publication(&snapshot, PublicationKind::Metadata)?;
        anyhow::bail!(UNSAFE);
    };
    let source = &selection.sources[0];
    let mut barriers = selection.barriers;
    let latest = if source.status == SourceStatus::Empty {
        let mut known = barriers
            .iter()
            .filter(|proof| proof.event().kind == Kind::Metadata);
        if let Some(previous) = known.next() {
            ensure!(
                known.next().is_none()
                    && previous.event().created_at <= Timestamp::now()
                    && previous.event().content == content
                    && previous.event().tags.is_empty(),
                "selected relay is empty but a different or richer signed profile is known; use Profile to review publication"
            );
            return Ok(Some(previous.clone()));
        }
        writeln!(
            std::io::stderr().lock(),
            "Publishing a new name profile can replace metadata unseen by this relay."
        )?;
        let event =
            EventBuilder::new(Kind::Metadata, content).finalize(identity.authority.signer()?)?;
        let proof = Evidence::parse(account, &serde_json::to_string(&event)?)?;
        Metadata::check_evidence(&proof).context(UNSAFE)?;
        barriers.push(proof.clone());
        Ok(Some(proof))
    } else {
        selection.latest
    };

    // Record signed history before either write, including a newer response
    // that prevents publication or a new event whose acknowledgement is lost.
    let snapshot = repository.remember(&snapshot, account, &barriers)?;
    source.require_complete()?;
    let profile = latest?.context("expected signed name profile")?;
    ensure!(
        profile.event().created_at <= Timestamp::now(),
        "future signed profile"
    );
    profile.check_binding(&mapping.name)?;
    // Address verification needs the signed binding only. A matching relay
    // document can contain display labels outside the interactive subset.
    if source.status == SourceStatus::Complete {
        return Ok(None);
    }
    let metadata = Metadata::parse(account, &profile.json())?;
    repository.cache_profile(&snapshot, &CachedProfile::new(metadata, Timestamp::now())?)?;
    Ok(Some(profile))
}

pub(super) async fn prepare(
    snapshot: &Snapshot,
    sources: &[Relay],
    name: &Alias,
) -> Result<Preflight<Preparation>> {
    public_name(name.as_str().to_owned()).context(Refusal("Choose a safe public name."))?;
    let Preflight::Checked(selection) = read(snapshot, sources).await? else {
        return Ok(Preflight::Withdraw);
    };
    let result = candidate(
        snapshot,
        &selection.barriers,
        selection.latest,
        selection.sources,
        name,
    )
    .await;
    Ok(Preflight::Checked(Preparation {
        evidence: selection.barriers,
        result,
    }))
}

async fn candidate(
    snapshot: &Snapshot,
    barriers: &[Evidence],
    latest: Result<Option<Evidence>>,
    sources: Vec<Source>,
    name: &Alias,
) -> Result<Candidate> {
    let account = snapshot.local.account();
    if let Err(error) = &latest
        && matches!(
            error.downcast_ref::<SelectionFailure>(),
            Some(SelectionFailure::IncompleteProfile)
        )
        && sources
            .iter()
            .all(|source| matches!(source.status, SourceStatus::Complete | SourceStatus::Empty))
        && let Some(cache) = snapshot.profiles.cached(account)
        && snapshot
            .discovery
            .publication(PublicationKind::Metadata)
            .is_some_and(|job| {
                job.targets.iter().any(|target| target.enabled)
                    && job.event_json() == cache.metadata().json()
            })
        && barriers
            .iter()
            .any(|e| e.event().id == cache.metadata().id())
    {
        let prior = cache.metadata();
        ensure!(
            prior.created_at() <= Timestamp::now(),
            Refusal("Latest profile is dated in the future.")
        );
        prior
            .ensure_editable()
            .context(Refusal("Ambiguous signed profile."))?;
        let handle = prior.name().context(Refusal(
            "Confirm the current profile on a source before editing it.",
        ))?;
        ensure!(
            prior.display_name() == Some(name.as_str()),
            Refusal("Reapprove the last public name first, then edit it.")
        );
        public_name(handle.to_owned()).context(Refusal("Unsafe signed profile name."))?;
        let preview = MetadataPreview {
            name: Some(handle.to_owned()),
            display_name: name.as_str().to_owned(),
            previous_display_name: Some(name.as_str().to_owned()),
            incomplete: vec![],
            preserved: "Exact signed retry, all fields and tags unchanged".into(),
        };
        return Ok(Candidate::Replay(Prepared {
            metadata: prior.clone(),
            preview,
        }));
    }
    let latest = latest.map_err(|error| match error.downcast_ref::<SelectionFailure>() {
        Some(SelectionFailure::Conflict) => {
            Refusal("Conflicting latest profiles. Resolve the conflict first.")
        }
        _ => Refusal("No complete response confirmed the latest profile."),
    })?;
    let mut incomplete = Vec::new();
    if latest.is_none() {
        ensure!(
            sources.len() >= 2,
            Refusal("A new profile needs at least two distinct sources.")
        );
    }
    for source in sources {
        match source.status {
            SourceStatus::Complete | SourceStatus::Empty => {}
            SourceStatus::Incomplete(_) | SourceStatus::Unavailable(_) => {
                ensure!(
                    latest.is_some(),
                    Refusal("A new profile needs complete responses from all sources.")
                );
                incomplete.push(source.relay);
            }
            SourceStatus::Invalid(_)
            | SourceStatus::InvalidSignature
            | SourceStatus::Unsupported => {
                anyhow::bail!(Refusal("Invalid profile response or signature."));
            }
        }
    }

    let mut fields = BTreeMap::<String, &RawValue>::new();
    let mut tags = nostr::event::Tags::new();
    let mut handle = name.as_str().to_owned();
    let mut previous_display_name = None;
    let mut now = Timestamp::now();
    if let Some(evidence) = &latest {
        let event = evidence.event();
        ensure!(
            event.created_at <= now,
            Refusal("Latest profile is dated in the future.")
        );
        let invalid = "Latest profile is malformed or contains an unsafe name.";
        let prior = Metadata::parse(account, &evidence.json()).context(Refusal(invalid))?;
        prior.ensure_editable().context(Refusal(invalid))?;
        for label in [prior.name(), prior.display_name()].into_iter().flatten() {
            public_name(label.to_owned()).context(Refusal(invalid))?;
        }
        previous_display_name = prior.display_name().map(str::to_owned);
        if let Some(existing) = prior.name() {
            handle = existing.to_owned();
        }
        // Metadata rejects duplicate keys before a map can collapse them.
        // RawValue preserves even extension numbers outside integer precision.
        fields = serde_json::from_str(&event.content).context(Refusal(invalid))?;
        tags = event.tags.clone();
        if event.created_at == now {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        now = Timestamp::now();
        ensure!(
            event.created_at < now,
            Refusal("Clock did not advance beyond the latest profile.")
        );
    }
    let preserved = describe(&fields, tags.len());
    let draft = to_raw_value(name.as_str())?;
    fields.entry("name".into()).or_insert(&draft);
    fields.insert("display_name".into(), &draft);
    let builder = EventBuilder::new(Kind::Metadata, serde_json::to_string(&fields)?)
        .tags(tags)
        .custom_created_at(now);
    let preview = MetadataPreview {
        name: Some(handle),
        display_name: name.as_str().to_owned(),
        previous_display_name,
        incomplete,
        preserved,
    };
    Ok(Candidate::Replace {
        account,
        builder,
        preview,
    })
}

// Neither extension keys nor values are safe terminal labels.
fn describe(fields: &BTreeMap<String, &RawValue>, tags: usize) -> String {
    let mut labels = Vec::new();
    let mut extensions = 0;
    for field in fields.keys() {
        match field.as_str() {
            "name" | "display_name" => {}
            "nip05" | "picture" | "about" | "banner" | "website" => labels.push(field.clone()),
            _ => extensions += 1,
        }
    }
    if extensions > 0 {
        labels.push(format!("{extensions} extra fields"));
    }
    labels.push(format!("{tags} tags"));
    labels.join(", ")
}

#[cfg(test)]
mod tests;
