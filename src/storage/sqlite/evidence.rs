//! Discovery history is separate from permissions. Signed evidence can be a
//! barrier even if it is not an importable roster. A binding records a past
//! verification, never proof that the domain still assigns that name.

use super::{Repository, Snapshot, discovery};
use crate::{
    domain::{
        account_profile::Kind,
        contact::{ContactId, ContactKind},
        identity::AccountId,
    },
    network::{discovery::evidence::Evidence, nip05::Identifier},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_OBSERVATIONS: usize = 2048;

pub(super) const TABLES: [(&str, &str); 2] = [
    (
        "discovery_bindings",
        "CREATE TABLE discovery_bindings (
        contact INTEGER PRIMARY KEY REFERENCES contacts(id),
        account TEXT NOT NULL REFERENCES approvals(account),
        name TEXT NOT NULL,
        proof TEXT NOT NULL
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "discovery_evidence",
        "CREATE TABLE discovery_evidence (
        account TEXT NOT NULL,
        id TEXT NOT NULL,
        event TEXT NOT NULL,
        PRIMARY KEY(account,id)
    ) STRICT, WITHOUT ROWID",
    ),
];

#[derive(Default, Debug, Clone, Eq, PartialEq)]
pub(crate) struct State {
    pub(crate) history: HashMap<AccountId, Vec<Evidence>>,
    pub(crate) bindings: BTreeMap<ContactId, Binding>,
}

impl State {
    pub(crate) fn remaining(&self) -> usize {
        MAX_OBSERVATIONS - self.history.values().map(Vec::len).sum::<usize>()
    }

    pub(crate) fn check_roster(&self, next: &crate::invitation::VerifiedInvitation) -> Result<()> {
        for prior in self.same_kind(next.account(), next.event()) {
            ensure!(
                next.event().created_at > prior.event().created_at,
                "roster conflicts with retained discovery evidence or predates it"
            );
            if let Ok(valid) = crate::invitation::VerifiedInvitation::parse(&prior.json()) {
                next.ensure_successor(&valid)?;
            }
        }
        Ok(())
    }

    pub(crate) fn check_profile(&self, account: AccountId, profile: &Evidence) -> Result<()> {
        let next = profile.event();
        ensure!(
            next.kind == nostr::event::Kind::Metadata
                && AccountId::from_public_key(next.pubkey)? == account,
            "signed profile does not match the confirmed account"
        );
        ensure!(
            self.same_kind(account, next)
                .all(|prior| next.created_at > prior.event().created_at),
            "signed profile conflicts with retained discovery evidence or predates it"
        );
        Ok(())
    }

    fn same_kind<'a>(
        &'a self,
        account: AccountId,
        next: &'a nostr::event::Event,
    ) -> impl Iterator<Item = &'a Evidence> {
        self.history
            .get(&account)
            .into_iter()
            .flatten()
            .filter(move |prior| prior.event().kind == next.kind && prior.event().id != next.id)
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct Binding {
    pub(crate) account: AccountId,
    pub(crate) name: Identifier,
    pub(crate) proof: Evidence,
}

pub(super) fn read(db: &Connection, snapshot: &Snapshot) -> Result<State> {
    let mut state = State::default();
    let mut statement =
        db.prepare("SELECT account,id,event FROM discovery_evidence ORDER BY account,id")?;
    let mut rows = statement.query([])?;
    let mut remaining = MAX_OBSERVATIONS;
    while let Some(row) = rows.next()? {
        ensure!(
            remaining > 0,
            "discovery evidence exceeds {MAX_OBSERVATIONS} events"
        );
        remaining -= 1;
        let account = AccountId::parse_npub(row.get_ref(0)?.as_str()?)?;
        let event = Evidence::parse(account, row.get_ref(2)?.as_str()?)?;
        ensure!(
            event.event().id.to_hex() == row.get_ref(1)?.as_str()?,
            "discovery evidence ID mismatch"
        );
        state.history.entry(account).or_default().push(event);
    }
    let mut statement = db.prepare("SELECT contact,account,name,proof FROM discovery_bindings")?;
    let mut rows = statement.query([])?;
    let mut names = HashSet::new();
    while let Some(row) = rows.next()? {
        let id = ContactId::new(row.get(0)?)?;
        let account = AccountId::parse_npub(row.get_ref(1)?.as_str()?)?;
        let name = Identifier::parse(row.get_ref(2)?.as_str()?)?;
        ensure!(
            names.insert(name.as_str().to_owned()),
            "duplicate discovery binding"
        );
        ensure!(
            snapshot
                .contact(id)
                .is_some_and(|c| c.kind == ContactKind::Verified(account))
                && snapshot
                    .approval(account)
                    .is_some_and(|a| !a.active().is_empty()),
            "address binding requires its active verified contact"
        );
        let proof = Evidence::parse(account, row.get_ref(3)?.as_str()?)?;
        proof.check_binding(&name)?;
        state.bindings.insert(
            id,
            Binding {
                account,
                name,
                proof,
            },
        );
    }
    Ok(state)
}

impl Snapshot {
    /// Only a live badge can survive reconciliation. A conflict or a signed
    /// successor dropping the address requires another explicit recheck.
    pub(crate) fn can_keep_verification(&self, id: ContactId) -> bool {
        let state = &self.discovery.evidence;
        let Some(binding) = state.bindings.get(&id) else {
            return false;
        };
        let mut successors = state
            .same_kind(binding.account, binding.proof.event())
            .filter(|proof| proof.event().created_at >= binding.proof.event().created_at);
        match successors.next() {
            None => true,
            Some(next) => {
                next.event().created_at > binding.proof.event().created_at
                    && successors.next().is_none()
                    && next.check_binding(&binding.name).is_ok()
            }
        }
    }

    /// An authenticated successor or competing profile makes a retry unsafe
    /// even when this lookup cannot supply a reviewable replacement.
    pub(crate) fn supersedes_publication(
        &self,
        account: AccountId,
        events: &[Evidence],
    ) -> Result<bool> {
        let Some(job) = self
            .discovery
            .publication(Kind::Metadata)
            .filter(|_| account == self.local.account())
        else {
            return Ok(false);
        };
        let approved = Evidence::parse(account, job.event_json())?;
        Ok(events.iter().any(|candidate| {
            candidate.event().kind == approved.event().kind
                && candidate.event().id != approved.event().id
                && candidate.event().created_at >= approved.event().created_at
        }))
    }
}

impl Repository {
    pub(crate) fn remember(
        &mut self,
        expected: &Snapshot,
        account: AccountId,
        events: &[Evidence],
    ) -> Result<Snapshot> {
        self.remember_with_profile(expected, account, events, None, None)
    }

    pub(crate) fn remember_with_profile(
        &mut self,
        expected: &Snapshot,
        account: AccountId,
        events: &[Evidence],
        profile: Option<&super::profiles::CachedProfile>,
        refresh: Option<(ContactId, super::profiles::refresh::RefreshCheck)>,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(current == expected, "discovery state changed during lookup");
            if current.supersedes_publication(account, events)? {
                discovery::invalidate(db, Kind::Metadata)?;
            }
            db.execute(
                "DELETE FROM discovery_evidence WHERE account=?1",
                [account.npub()],
            )?;
            for event in events {
                db.execute(
                    "INSERT INTO discovery_evidence(account,id,event) VALUES(?1,?2,?3)",
                    params![account.npub(), event.event().id.to_hex(), event.json()],
                )?;
            }
            if let Some(profile) = profile {
                ensure!(
                    events
                        .iter()
                        .any(|e| e.event().id == profile.metadata().id()),
                    "profile missing from retained evidence"
                );
                profile.save_for(db, current, account)?;
            }
            if let Some((id, check)) = refresh {
                ensure!(
                    current
                        .contact(id)
                        .is_some_and(|row| row.kind == ContactKind::Verified(account)),
                    "profile check belongs to another account"
                );
                check.save(db, id)?;
            }
            Ok(())
        })
    }

    pub(crate) fn set_binding(
        &mut self,
        expected: &Snapshot,
        id: ContactId,
        binding: Option<&Binding>,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "contact or binding changed during verification"
            );
            match binding {
                Some(binding) => binding.save(db, current, id),
                None => {
                    ensure!(
                        db.execute(
                            "DELETE FROM discovery_bindings WHERE contact=?1",
                            [id.get()]
                        )? == 1,
                        "missing discovery binding for contact {}",
                        id.get()
                    );
                    Ok(())
                }
            }
        })
    }
}

impl Binding {
    pub(super) fn save(&self, db: &Connection, current: &Snapshot, id: ContactId) -> Result<()> {
        current
            .discovery
            .evidence
            .check_profile(self.account, &self.proof)?;
        self.proof.check_binding(&self.name)?;
        db.execute(
            "INSERT INTO discovery_bindings(contact,account,name,proof) VALUES(?1,?2,?3,?4)
             ON CONFLICT(contact) DO UPDATE SET account=excluded.account,name=excluded.name,proof=excluded.proof",
            params![id.get(),self.account.npub(),self.name.as_str(),self.proof.json()],
        )?;
        Ok(())
    }
}
