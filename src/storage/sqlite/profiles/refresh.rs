//! A check belongs to the stable verified contact and requires background
//! consent. No refresh operation here performs a lookup or alters a grant.

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use rusqlite::{Connection, params};

use super::{Repository, Snapshot, State, active};
use crate::domain::{
    contact::{ContactId, ContactKind},
    friend::RefreshResult,
    nostr::{MAX_RELAYS, Relay},
};

impl RefreshResult {
    fn code(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Empty => "empty",
            Self::Failure => "failure",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RefreshCheck {
    pub result: RefreshResult,
    next_eligible: Timestamp,
}

impl RefreshCheck {
    /// Absence of a check is represented by absence of the row. A scheduled
    /// check always has a positive Unix timestamp representable in SQLite.
    pub fn new(result: RefreshResult, next_eligible: Timestamp) -> Result<Self> {
        ensure!(!next_eligible.is_zero(), "missing refresh eligibility time");
        super::seconds(next_eligible)?;
        Ok(Self {
            result,
            next_eligible,
        })
    }

    pub fn next_eligible(&self) -> Timestamp {
        self.next_eligible
    }
}

impl State {
    pub(super) fn read_refresh(&mut self, db: &Connection, snapshot: &Snapshot) -> Result<()> {
        let mut statement = db.prepare("SELECT relay FROM refresh_relays")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            ensure!(
                self.refresh_relays.len() < MAX_RELAYS,
                "too many refresh relays"
            );
            let text = row.get_ref(0)?.as_str()?;
            let relay = Relay::saved(text)?;
            ensure!(relay.as_str() == text, "noncanonical refresh relay");
            self.refresh_relays.insert(relay);
        }

        let mut statement =
            db.prepare("SELECT contact,next_eligible,result FROM refresh_checks")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            ensure!(
                !self.refresh_relays.is_empty(),
                "refresh check without relay consent"
            );
            let id = ContactId::new(row.get(0)?)?;
            ensure!(
                matches!(snapshot.contact(id).map(|contact| &contact.kind),
                    Some(ContactKind::Verified(account)) if active(snapshot, *account)),
                "refresh requires an active verified contact ({})",
                id.get()
            );
            let next_eligible = Timestamp::try_from(row.get::<_, i64>(1)?)
                .context("negative refresh eligibility time")?;
            let code = row.get_ref(2)?.as_str()?;
            let result = [
                RefreshResult::Success,
                RefreshResult::Empty,
                RefreshResult::Failure,
            ]
            .into_iter()
            .find(|value| value.code() == code)
            .context("unknown refresh result")?;
            self.checks
                .insert(id, RefreshCheck::new(result, next_eligible)?);
        }
        Ok(())
    }
}

impl Repository {
    /// Replace the explicitly reviewed destinations. Withdrawing all consent
    /// cancels every check, including those for previously failed lookups.
    pub fn set_refresh_relays(
        &mut self,
        expected: &Snapshot,
        relays: &[Relay],
    ) -> Result<Snapshot> {
        ensure!(
            relays.len() <= MAX_RELAYS,
            "refresh exceeds {MAX_RELAYS} relays"
        );
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "refresh decisions changed since review"
            );
            replace_consent(db, relays)
        })
    }

    pub fn record_refresh(
        &mut self,
        expected: &Snapshot,
        contact: ContactId,
        check: RefreshCheck,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(current == expected, "refresh decision changed during check");
            check.save(db, contact)
        })
    }
}

pub(in crate::storage::sqlite) fn replace_consent(db: &Connection, relays: &[Relay]) -> Result<()> {
    db.execute("DELETE FROM refresh_relays", [])?;
    for relay in relays {
        relay.ensure_persistable()?;
        db.execute(
            "INSERT INTO refresh_relays(relay) VALUES(?1)",
            [relay.as_str()],
        )?;
    }
    if relays.is_empty() {
        db.execute("DELETE FROM refresh_checks", [])?;
    }
    Ok(())
}

impl RefreshCheck {
    pub(in crate::storage::sqlite) fn save(
        self,
        db: &Connection,
        contact: ContactId,
    ) -> Result<()> {
        db.execute(
                "INSERT INTO refresh_checks(contact,next_eligible,result) VALUES(?1,?2,?3)
                 ON CONFLICT(contact) DO UPDATE SET next_eligible=excluded.next_eligible,result=excluded.result",
                params![contact.get(),super::seconds(self.next_eligible)?,self.result.code()],
            )?;
        Ok(())
    }
}
