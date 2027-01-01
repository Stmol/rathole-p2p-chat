//! Runtime decisions are relative to the state reviewed by the caller.
//! No external report or credential access runs inside the write transaction.

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;

use super::{
    LocalIdentity, Repository, Role, Snapshot, discovery, evidence::Binding, ownership,
    profiles::CachedProfile, schema,
};
use crate::{
    domain::{
        account_profile::Kind,
        contact::{Alias, ApprovalAction, ApprovalRefusal, ContactKind},
        identity::{AccountId, PeerId},
    },
    invitation::{ConfirmedInvitation, VerifiedInvitation},
};

enum RosterUpdate<'a> {
    Issue(&'a VerifiedInvitation),
    Link(&'a VerifiedInvitation),
}

impl Repository {
    pub fn set_display_name(&mut self, expected: &Snapshot, name: Alias) -> Result<Snapshot> {
        super::snapshot::check_name(&name, &expected.local)?;
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile changed before saving display name"
            );
            db.execute(
                "UPDATE local SET display_name=?1 WHERE id=1",
                [name.as_str()],
            )?;
            Ok(())
        })
    }

    /// The caller independently confirmed the account. Report which disabled
    /// devices will be restored before taking the write lock.
    pub(crate) fn accept(
        &mut self,
        invitation: ConfirmedInvitation,
        before_save: impl FnOnce(&VerifiedInvitation, &[PeerId]) -> Result<()>,
    ) -> Result<Snapshot> {
        self.accept_with_clock(invitation, Timestamp::now, before_save)
    }

    pub(in crate::storage) fn accept_with_clock(
        &mut self,
        invitation: ConfirmedInvitation,
        now: impl Fn() -> Timestamp,
        before_save: impl FnOnce(&VerifiedInvitation, &[PeerId]) -> Result<()>,
    ) -> Result<Snapshot> {
        let expected = self.load()?;
        let next = invitation.into_verified(now())?;
        let (action, restored) = expected.assess(&next)?;
        ensure!(
            !matches!(action, ApprovalAction::Link(_)),
            "active device-only contact; separate conversion approval is required"
        );
        before_save(&next, &restored)?;
        self.save_approval(&expected, &next, action, None, None, now)
    }

    pub(crate) fn accept_reviewed(
        &mut self,
        expected: &Snapshot,
        invitation: ConfirmedInvitation,
        action: ApprovalAction,
        binding: Option<&Binding>,
        profile: Option<&CachedProfile>,
        now: impl Fn() -> Timestamp,
    ) -> Result<Snapshot> {
        let next = invitation
            .into_verified(now())
            .context(ApprovalRefusal::Stale)?;
        self.save_approval(expected, &next, action, binding, profile, now)
    }

    fn save_approval(
        &mut self,
        expected: &Snapshot,
        next: &VerifiedInvitation,
        action: ApprovalAction,
        binding: Option<&Binding>,
        profile: Option<&CachedProfile>,
        now: impl Fn() -> Timestamp,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(current == expected, "account decision changed since review");
            ensure!(current.assess(next)?.0 == action, ApprovalRefusal::Stale);
            next.check_window(now())?;
            let id = match action {
                ApprovalAction::Link(_) => anyhow::bail!("separate conversion approval required"),
                ApprovalAction::AlreadyAdded(id) => id,
                ApprovalAction::Add | ApprovalAction::Update(_) => {
                    ownership::approve(db, current, next)?
                }
            };
            if let Some(binding) = binding {
                binding.save(db, current, id)?;
            }
            if let Some(profile) = profile {
                ensure!(
                    profile.metadata().account() == next.account(),
                    "profile belongs to another account"
                );
                profile.save(db, current)?;
            }
            Ok(())
        })
    }
}

impl Snapshot {
    /// A second signature over the same event ID is still a replay.
    pub(crate) fn check_replay(&self, next: &VerifiedInvitation) -> Result<bool> {
        let Some(row) = self
            .approval(next.account())
            .filter(|row| row.event.event().id == next.event().id)
        else {
            return Ok(false);
        };
        if row.active() != next.peers() {
            return Err(anyhow::Error::new(ApprovalRefusal::Stale)
                .context("a newer invitation is required after local removal"));
        }
        Ok(true)
    }

    pub(crate) fn assess(
        &self,
        next: &VerifiedInvitation,
    ) -> Result<(ApprovalAction, Vec<PeerId>)> {
        self.discovery.evidence.check_roster(next)?;
        let account = next.account();
        ensure!(
            account != self.local.account && !next.peers().contains(&self.local.peer),
            ApprovalRefusal::Local
        );
        ensure!(
            !matches!(self.local.role, Role::Pending(_)),
            "pending identity cannot approve contacts"
        );
        for peer in next.peers() {
            if let Some(grant) = self.owner(peer) {
                match self.identities[&grant.contact].kind {
                    ContactKind::Device(_) => {
                        let (_, matched) = ownership::conversion_match(self, next)
                            .context(ApprovalRefusal::Conflict)
                            .context("device-only contact cannot be merged with other contacts")?;
                        return Ok((ApprovalAction::Link(matched.contact), Vec::new()));
                    }
                    ContactKind::Verified(owner) => {
                        ensure!(owner == account, ApprovalRefusal::Conflict)
                    }
                }
            }
        }
        let mut restored = Vec::new();
        let action = if let Some(row) = self.approval(account) {
            let id = self
                .identities()
                .find(|row| row.kind == ContactKind::Verified(account))
                .expect("approval has a contact")
                .id;
            restored.extend(
                next.peers()
                    .iter()
                    .filter(|peer| row.event.peers().contains(peer) && !row.active.contains(peer))
                    .cloned(),
            );
            if self.check_replay(next)? {
                ApprovalAction::AlreadyAdded(id)
            } else {
                next.ensure_successor(&row.event)?;
                ApprovalAction::Update(id)
            }
        } else {
            ApprovalAction::Add
        };
        Ok((action, restored))
    }
}

impl Repository {
    pub(crate) fn request(
        &mut self,
        expected: &LocalIdentity,
        owner: AccountId,
        request: &str,
    ) -> Result<()> {
        let pending = LocalIdentity::new(
            owner,
            expected.peer.clone(),
            Role::Pending(request.to_owned()),
        )?;
        self.edit(|db, current| {
            ensure!(
                &current.local == expected,
                "identity changed before request"
            );
            ensure!(
                current.devices.is_empty() && current.approvals.is_empty(),
                "cannot link a profile with existing contacts or approval history"
            );
            match &expected.role {
                Role::Owner(None) => ensure!(
                    expected.account != owner,
                    "cannot request a link to this profile's own account"
                ),
                Role::Pending(_) if expected == &pending => return Ok(()),
                Role::Pending(_) => {
                    anyhow::bail!("pending request does not match owner or local device")
                }
                Role::Linked(_) => anyhow::bail!("profile already linked"),
                Role::Owner(Some(_)) => {
                    anyhow::bail!("profile has signed roster history; use a clean profile")
                }
            }
            // A pending device cannot inherit the prior owner's profile or consent.
            discovery::invalidate(db, Kind::Metadata)?;
            db.execute("DELETE FROM profiles", [])?;
            db.execute("DELETE FROM refresh_relays", [])?;
            db.execute("UPDATE local SET display_name=NULL WHERE id=1", [])?;
            schema::save_identity(db, &pending)
        })
        .map(drop)
    }

    pub(crate) fn link(
        &mut self,
        expected: &LocalIdentity,
        invitation: ConfirmedInvitation,
    ) -> Result<()> {
        let event = invitation.into_verified(Timestamp::now())?;
        self.update_roster(expected, RosterUpdate::Link(&event))
    }

    pub(crate) fn save_roster(
        &mut self,
        expected: &LocalIdentity,
        roster: &VerifiedInvitation,
    ) -> Result<()> {
        self.update_roster(expected, RosterUpdate::Issue(roster))
    }

    fn update_roster(&mut self, expected: &LocalIdentity, update: RosterUpdate<'_>) -> Result<()> {
        let (event, role, prior) = match update {
            RosterUpdate::Issue(event) => {
                let Role::Owner(prior) = &expected.role else {
                    anyhow::bail!("only the owner can issue rosters");
                };
                (event, Role::Owner(Some(event.json())), prior.as_deref())
            }
            RosterUpdate::Link(event) => {
                let prior = match &expected.role {
                    Role::Owner(_) => {
                        anyhow::bail!("run devices request on this device before linking")
                    }
                    Role::Pending(_) => None,
                    Role::Linked(json) => Some(json.as_str()),
                };
                (event, Role::Linked(event.json()), prior)
            }
        };
        let next = LocalIdentity::new(expected.account, expected.peer.clone(), role)?;
        self.edit(|db, current| {
            ensure!(
                &current.local == expected,
                "identity changed before roster update"
            );
            if matches!(next.role, Role::Linked(_)) {
                current.discovery.evidence.check_roster(event)?;
                event.check_window(Timestamp::now())?;
            }
            if let Some(json) = prior {
                let prior = VerifiedInvitation::parse(json)?;
                if event.event_id() == prior.event_id() {
                    return Ok(());
                }
                event.ensure_successor(&prior)?;
            }
            // A new signed roster never inherits a previous release decision.
            discovery::invalidate(db, Kind::Roster)?;
            schema::save_identity(db, &next)
        })
        .map(drop)
    }
}
