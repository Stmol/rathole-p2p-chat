//! Runtime decisions are relative to the state reviewed by the caller.
//! No external report or credential access runs inside the write transaction.

use std::collections::HashMap;

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use rusqlite::{Connection, params};

use super::{LocalIdentity, Repository, Role, Snapshot, schema};
use crate::{
    domain::{
        contact::Contact,
        identity::{AccountId, PeerId},
    },
    invitation::{ConfirmedInvitation, VerifiedInvitation, canonical_peer},
};

pub(super) fn insert_device(db: &Connection, peer: &PeerId) -> Result<()> {
    db.execute("INSERT INTO grants(peer) VALUES (?1)", [peer.as_str()])?;
    Ok(())
}

pub(super) fn save_approval(
    db: &Connection,
    event: &VerifiedInvitation,
    active: &[PeerId],
) -> Result<()> {
    let npub = event.account().npub();
    db.execute(
        "INSERT INTO approvals(account,event) VALUES (?1,?2)
        ON CONFLICT(account) DO UPDATE SET event = excluded.event",
        params![npub, event.json()],
    )?;
    db.execute("DELETE FROM grants WHERE account = ?1", [&npub])?;
    for peer in active {
        db.execute(
            "INSERT INTO grants(peer,account) VALUES (?1,?2)",
            params![peer.as_str(), npub],
        )?;
    }
    Ok(())
}

impl Snapshot {
    pub fn contacts(&self) -> Vec<Contact> {
        let mut contacts: Vec<_> = self.devices.iter().cloned().map(Contact::new).collect();
        for row in &self.approvals {
            contacts.extend(
                row.active
                    .iter()
                    .map(|peer| Contact::approved(peer.clone(), row.account())),
            );
        }
        contacts.sort_by(|a, b| a.peer_id().cmp(b.peer_id()));
        contacts
    }
}

enum RosterUpdate<'a> {
    Issue(&'a VerifiedInvitation),
    Link(&'a VerifiedInvitation),
}

impl Repository {
    /// A session may add device-only contacts and withdraw existing grants.
    /// It cannot manufacture an association or convert an existing contact.
    pub(crate) fn replace(
        &mut self,
        expected: &Snapshot,
        contacts: &[Contact],
    ) -> Result<Snapshot> {
        let mut desired = HashMap::new();
        for contact in contacts {
            let peer = contact.peer_id();
            canonical_peer(peer.as_str())?;
            ensure!(
                desired.insert(peer, contact.account_id()).is_none(),
                "duplicate contact {}",
                peer.as_str()
            );
        }
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "contact decisions changed since review"
            );
            for contact in current.contacts() {
                let peer = contact.peer_id();
                if let Some(owner) = desired.remove(peer) {
                    ensure!(
                        owner == contact.account_id(),
                        "cannot change contact owner for {}",
                        peer.as_str()
                    );
                } else {
                    db.execute("DELETE FROM grants WHERE peer = ?1", [peer.as_str()])?;
                }
            }
            for (peer, owner) in desired {
                ensure!(
                    owner.is_none(),
                    "unapproved signed contact {}",
                    peer.as_str()
                );
                insert_device(db, peer)?;
            }
            Ok(())
        })
        .context("could not save contact decisions")
    }

    /// The caller independently confirmed the account. Report which disabled
    /// devices will be restored before taking the write lock.
    pub(crate) fn accept(
        &mut self,
        invitation: ConfirmedInvitation,
        before_save: impl FnOnce(&VerifiedInvitation, &[PeerId]) -> Result<()>,
    ) -> Result<()> {
        self.accept_with_clock(invitation, Timestamp::now, before_save)
    }

    pub(in crate::storage) fn accept_with_clock(
        &mut self,
        invitation: ConfirmedInvitation,
        now: impl Fn() -> Timestamp,
        before_save: impl FnOnce(&VerifiedInvitation, &[PeerId]) -> Result<()>,
    ) -> Result<()> {
        let expected = self.load()?;
        let next = invitation.into_verified(now())?;
        let mut restored = Vec::new();
        if let Some(previous) = expected.approval(next.account()) {
            restored.extend(
                next.peers()
                    .iter()
                    .filter(|peer| {
                        previous.event.peers().contains(peer) && !previous.active.contains(peer)
                    })
                    .cloned(),
            );
        }
        let account = next.account();
        let previous = expected.approval(account);
        let replay = previous.is_some_and(|row| row.event.event_id() == next.event_id());
        if let Some(row) = previous {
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
                current.local == expected.local && current.approval(account) == previous,
                "account decision changed since review"
            );
            next.check_window(now())?;
            if !replay {
                save_approval(db, &next, next.peers())?;
            }
            Ok(())
        })
        .map(drop)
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
                event.check_window(Timestamp::now())?;
            }
            if let Some(json) = prior {
                let prior = VerifiedInvitation::parse(json)?;
                if event.event_id() == prior.event_id() {
                    return Ok(());
                }
                event.ensure_successor(&prior)?;
            }
            schema::save_identity(db, &next)
        })
        .map(drop)
    }
}
