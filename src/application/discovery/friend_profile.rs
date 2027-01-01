//! A relay can supply an authenticated profile that cannot safely be stored.
//! Keep its timestamp for this session, without retaining its body or logging
//! it. Safe competing signatures still belong in the durable history.

use anyhow::{Result, ensure};
use nostr::{event::Kind, types::Timestamp};

use crate::{
    application::contacts::ContactBook,
    domain::identity::AccountId,
    network::discovery::evidence::Evidence,
    storage::sqlite::profiles::{CachedProfile, metadata::Metadata},
};

pub(super) struct FriendProfile {
    pub proof: Result<Option<Evidence>>,
    pub cache: Option<CachedProfile>,
    pub warning: Option<&'static str>,
}

/// Keep every competing ID at the newest eligible timestamp. The winner
/// itself was selected against the complete, unfiltered signed observations.
pub(super) fn retain_latest_profiles(barriers: &mut Vec<Evidence>) {
    let latest = barriers
        .iter()
        .filter(|e| e.event().kind == Kind::Metadata)
        .map(|e| e.event().created_at)
        .max();
    barriers.retain(|e| e.event().kind != Kind::Metadata || Some(e.event().created_at) == latest);
}

impl ContactBook {
    /// Browsing must honor the same local barriers as a committed name
    /// refresh without recording any observation of its own.
    pub(super) fn check_friend_profile(
        &self,
        account: AccountId,
        proof: &Evidence,
        now: Timestamp,
    ) -> Result<()> {
        let event = proof.event();
        ensure!(event.created_at <= now, "future signed profile");
        ensure!(
            self.unsafe_profiles
                .get(&account)
                .is_none_or(|at| event.created_at > *at),
            super::metadata::UNSAFE
        );
        if let Some(cache) = self.current()?.profiles.cached(account) {
            ensure!(
                event.id == cache.metadata().id()
                    || event.created_at > cache.metadata().created_at(),
                "profile conflicts with current cache or predates it"
            );
        }
        Ok(())
    }

    /// The caller merges the full retained history before selection and
    /// persists the resulting safe barriers regardless of the label outcome.
    pub(super) fn friend_profile(
        &mut self,
        account: AccountId,
        barriers: &mut Vec<Evidence>,
        latest: Result<Option<Evidence>>,
        now: Timestamp,
    ) -> Result<FriendProfile> {
        barriers.retain(|proof| {
            let event = proof.event();
            if event.kind != Kind::Metadata || Metadata::check_evidence(proof).is_ok() {
                return true;
            }
            self.unsafe_profiles
                .entry(account)
                .and_modify(|at| *at = (*at).max(event.created_at))
                .or_insert(event.created_at);
            false
        });
        retain_latest_profiles(barriers);
        let snapshot = self.current()?;

        let proof = latest.and_then(|candidate| {
            if let Some(proof) = &candidate {
                self.check_friend_profile(account, proof, now)?;
            }
            Ok(candidate)
        });
        let (cache, warning) = match &proof {
            Ok(Some(proof)) => {
                let candidate = Metadata::parse(account, &proof.json()).and_then(|metadata| {
                    metadata.ensure_presentable()?;
                    CachedProfile::new(metadata, now)
                });
                match candidate {
                    Ok(_)
                        if snapshot
                            .profiles
                            .cached(account)
                            .is_some_and(|prior| prior.fetched_at() > now) =>
                    {
                        (None, Some("Local clock predates the cached profile check"))
                    }
                    Ok(profile) => (Some(profile), None),
                    Err(_) => (None, Some("Invalid or unsafe signed public profile")),
                }
            }
            Ok(None) => (None, None),
            Err(_) => (None, Some("Latest public profile could not be confirmed")),
        };
        Ok(FriendProfile {
            proof,
            cache,
            warning,
        })
    }
}
