//! Runtime decisions are relative to the state reviewed by the caller.
//! No external report or credential access runs inside the write transaction.

use anyhow::{Result, ensure};
use nostr::types::Timestamp;

use super::{LocalIdentity, Repository, Role, Snapshot, ownership, schema};
use crate::{
    domain::{
        contact::{Alias, ContactKind},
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
        expected.discovery.evidence.check_roster(&next)?;
        let account = next.account();
        ensure!(
            account != expected.local.account && !next.peers().contains(&expected.local.peer),
            "cannot approve the local account or device"
        );
        for peer in next.peers() {
            if let Some(grant) = expected.owner(peer) {
                match expected.identities[&grant.contact].kind {
                    ContactKind::Device(_) => anyhow::bail!(
                        "endpoint {} already has an active device-only contact; separate conversion approval is required",
                        peer.as_str()
                    ),
                    ContactKind::Verified(owner) => ensure!(
                        owner == account,
                        "endpoint {} already belongs to another verified contact",
                        peer.as_str()
                    ),
                }
            }
        }
        let mut restored = Vec::new();
        let previous = expected.approval(account);
        let replay = previous.is_some_and(|row| row.event.event_id() == next.event_id());
        if let Some(row) = previous {
            restored.extend(
                next.peers()
                    .iter()
                    .filter(|peer| row.event.peers().contains(peer) && !row.active.contains(peer))
                    .cloned(),
            );
            if replay {
                ensure!(
                    row.active() == next.peers(),
                    "a newer invitation is required after local removal"
                );
            } else {
                next.ensure_successor(&row.event)?;
            }
        }
        before_save(&next, &restored)?;
        self.edit(|db, current| {
            ensure!(
                current == &expected,
                "account decision changed since review"
            );
            next.check_window(now())?;
            if !replay {
                ownership::approve(db, current, &next)?;
            }
            Ok(())
        })
    }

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
            // A pending device cannot inherit the prior owner's local name.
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
            super::discovery::invalidate(db)?;
            schema::save_identity(db, &next)
        })
        .map(drop)
    }
}
