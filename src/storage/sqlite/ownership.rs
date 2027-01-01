//! Allocate IDs inside the transaction that publishes them. Neither a deleted
//! contact nor a retired grant makes its number available for reuse.

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use rusqlite::{Connection, params};

use super::{Conversion, Edit, Repository, Snapshot, evidence::Binding, profiles::CachedProfile};
use crate::{
    domain::{
        contact::{ContactId, ContactKind, Grant, GrantId, LocalContact},
        identity::{AccountId, PeerId},
    },
    invitation::{ConfirmedInvitation, VerifiedInvitation},
};

pub(super) fn insert_contact(db: &Connection, account: Option<AccountId>) -> Result<ContactId> {
    let next = db
        .query_row(
            "UPDATE counters SET contact=contact+1 WHERE id=1 AND contact < ?1 RETURNING contact",
            [i64::MAX],
            |row| row.get(0),
        )
        .context("unable to allocate contact ID; counter exhausted or unavailable")?;
    let id = ContactId::new(next)?;
    db.execute(
        "INSERT INTO contacts(id,account) VALUES(?1,?2)",
        params![id.get(), account.map(AccountId::npub)],
    )?;
    Ok(id)
}

pub(super) fn insert_grant(db: &Connection, peer: &PeerId, contact: ContactId) -> Result<()> {
    let next = db
        .query_row(
            "UPDATE counters SET grant=grant+1 WHERE id=1 AND grant < ?1 RETURNING grant",
            [i64::MAX],
            |row| row.get(0),
        )
        .context("unable to allocate grant ID; counter exhausted or unavailable")?;
    let id = GrantId::new(next)?;
    db.execute(
        "INSERT INTO grants(peer,id,contact) VALUES(?1,?2,?3)",
        params![peer.as_str(), id.get(), contact.get()],
    )
    .with_context(|| {
        format!(
            "could not grant endpoint {} to contact {}",
            peer.as_str(),
            contact.get()
        )
    })?;
    Ok(())
}

pub(super) fn save_event(db: &Connection, event: &VerifiedInvitation) -> Result<()> {
    db.execute(
        "INSERT INTO approvals(account,event) VALUES (?1,?2)
        ON CONFLICT(account) DO UPDATE SET event = excluded.event",
        params![event.account().npub(), event.json()],
    )?;
    Ok(())
}

pub(super) fn approve(
    db: &Connection,
    current: &Snapshot,
    event: &VerifiedInvitation,
) -> Result<ContactId> {
    let account = event.account();
    save_event(db, event)?;
    let contact = match current
        .identities()
        .find(|row| row.kind == ContactKind::Verified(account))
    {
        Some(row) => row.id,
        None => insert_contact(db, Some(account))?,
    };
    if let Some(previous) = current.approval(account) {
        for peer in previous
            .active()
            .iter()
            .filter(|peer| !event.peers().contains(peer))
        {
            db.execute("DELETE FROM grants WHERE peer=?1", [peer.as_str()])?;
        }
    }
    for peer in event.peers() {
        if !current
            .owner(peer)
            .is_some_and(|grant| grant.contact == contact)
        {
            insert_grant(db, peer, contact)?;
        }
    }
    Ok(contact)
}

impl Repository {
    pub fn apply(&mut self, expected: &Snapshot, edit: Edit) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "contact decisions changed since review"
            );
            match edit {
                #[cfg(test)]
                Edit::Add(peer) => {
                    crate::invitation::canonical_peer(peer.as_str())?;
                    ensure!(
                        peer != current.local.peer && current.owner(&peer).is_none(),
                        "local or already approved endpoint {}",
                        peer.as_str()
                    );
                    insert_grant(db, &peer, insert_contact(db, None)?)?;
                }
                Edit::Remove(id) => {
                    let grant = current
                        .permissions
                        .values()
                        .find(|grant| grant.id == id)
                        .with_context(|| format!("unknown grant {}", id.get()))?;
                    db.execute("DELETE FROM grants WHERE id=?1", [id.get()])?;
                    retire_if_inactive(db, grant.contact)?;
                }
                Edit::RemoveContact(id) => {
                    ensure!(
                        db.execute("DELETE FROM grants WHERE contact=?1", [id.get()])? > 0,
                        "no active grants for contact {}",
                        id.get()
                    );
                    retire_if_inactive(db, id)?;
                }
                Edit::Rename(id, alias) => set_alias(db, id, Some(alias.as_str()))?,
                Edit::ClearAlias(id) => set_alias(db, id, None)?,
            }
            Ok(())
        })
        .context("could not save contact decisions")
    }

    /// The caller explicitly confirmed the consumed review. A regrant,
    /// intervening approval or expired event invalidates that decision.
    pub(crate) fn convert(
        &mut self,
        review: Conversion,
        binding: Option<&Binding>,
        profile: Option<&CachedProfile>,
        now: impl Fn() -> Timestamp,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == &review.expected,
                "contact decisions changed since conversion review"
            );
            let event = VerifiedInvitation::parse(&review.event.json())?;
            ensure!(event == review.event, "conversion proof changed");
            event.check_window(now())?;
            let (peer, grant) = conversion_match(current, &event)?;
            ensure!(
                grant == review.grant && peer == &review.peer,
                "conversion grant changed"
            );
            db.execute("DELETE FROM grants WHERE id=?1", [grant.id.get()])?;
            save_event(db, &event)?;
            ensure!(
                db.execute(
                    "UPDATE contacts SET account=?1 WHERE id=?2 AND account IS NULL",
                    params![event.account().npub(), grant.contact.get()]
                )? == 1,
                "independent contact disappeared"
            );
            for member in event.peers() {
                insert_grant(db, member, grant.contact)?;
            }
            if let Some(binding) = binding {
                binding.save(db, current, grant.contact)?;
            }
            if let Some(profile) = profile {
                profile.save_for(db, current, event.account())?;
            }
            Ok(())
        })
    }
}

fn set_alias(db: &Connection, id: ContactId, alias: Option<&str>) -> Result<()> {
    ensure!(
        db.execute(
            "UPDATE contacts SET alias=?1 WHERE id=?2",
            params![alias, id.get()]
        )? == 1,
        "unknown contact {}",
        id.get()
    );
    Ok(())
}

fn retire_if_inactive(db: &Connection, contact: ContactId) -> Result<()> {
    if db
        .prepare("SELECT 1 FROM grants WHERE contact=?1")?
        .exists([contact.get()])?
    {
        return Ok(());
    }
    db.execute(
        "DELETE FROM profiles WHERE account=(SELECT account FROM contacts WHERE id=?1)",
        [contact.get()],
    )?;
    db.execute(
        "DELETE FROM refresh_checks WHERE contact=?1",
        [contact.get()],
    )?;
    db.execute(
        "DELETE FROM discovery_bindings WHERE contact=?1",
        [contact.get()],
    )?;
    db.execute(
        "DELETE FROM contacts WHERE id=?1 AND account IS NULL",
        [contact.get()],
    )?;
    Ok(())
}

pub(super) fn conversion_match<'a>(
    snapshot: &Snapshot,
    event: &'a VerifiedInvitation,
) -> Result<(&'a PeerId, Grant)> {
    snapshot.discovery.evidence.check_roster(event)?;
    ensure!(
        !matches!(snapshot.local.role, super::Role::Pending(_)),
        "pending identity cannot convert contacts"
    );
    ensure!(
        event.account() != snapshot.local.account && !event.peers().contains(&snapshot.local.peer),
        "cannot convert a local account or endpoint"
    );
    ensure!(
        snapshot.approval(event.account()).is_none(),
        "account already has contact history"
    );
    let mut matched = None;
    for peer in event.peers() {
        if let Some(grant) = snapshot.owner(peer) {
            ensure!(
                matches!(
                    snapshot.identities[&grant.contact].kind,
                    ContactKind::Device(_)
                ),
                "endpoint already belongs to a verified contact"
            );
            ensure!(
                matched.is_none(),
                "multiple independent contacts match the roster"
            );
            matched = Some((peer, grant));
        }
    }
    matched.context("no independent contact matches the active roster")
}

impl Conversion {
    pub(crate) fn review(
        expected: Snapshot,
        invitation: ConfirmedInvitation,
        now: Timestamp,
    ) -> Result<Self> {
        let event = invitation.into_verified(now)?;
        let (peer, grant) = conversion_match(&expected, &event)?;
        Ok(Self {
            expected,
            peer: peer.clone(),
            event,
            grant,
        })
    }
    pub(crate) fn event(&self) -> &VerifiedInvitation {
        &self.event
    }
    pub(crate) fn peer(&self) -> &PeerId {
        &self.peer
    }
    pub(crate) fn grant(&self) -> Grant {
        self.grant
    }
    pub(crate) fn contact(&self) -> &LocalContact {
        &self.expected.identities[&self.grant.contact]
    }
}
