//! A signed cache entry grants no permission, replaces no discovery evidence
//! and never changes the event approved for publication. Eligibility is checked
//! on the complete post-edit snapshot, including grants made in the same edit.
//! Background consent is a separate, explicit set. Changing lookup settings
//! never adds destinations. Losing consent or the final grant clears schedules.

pub mod metadata;
pub mod refresh;

use metadata::Metadata;
use refresh::RefreshCheck;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use rusqlite::{Connection, params};

use super::{Repository, Role, Snapshot, seconds};
use crate::domain::{contact::ContactId, identity::AccountId, nostr::Relay};

pub(super) const TABLES: [(&str, &str); 3] = [
    (
        "profiles",
        "CREATE TABLE profiles (
        account TEXT PRIMARY KEY,
        name TEXT,
        display_name TEXT,
        event_id TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        fetched_at INTEGER NOT NULL,
        event TEXT NOT NULL
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "refresh_checks",
        "CREATE TABLE refresh_checks (
        contact INTEGER PRIMARY KEY REFERENCES contacts(id),
        next_eligible INTEGER NOT NULL,
        result TEXT NOT NULL
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "refresh_relays",
        "CREATE TABLE refresh_relays (
        relay TEXT PRIMARY KEY
    ) STRICT, WITHOUT ROWID",
    ),
];

pub(super) fn install(db: &Connection) -> Result<()> {
    for (_, sql) in TABLES {
        db.execute(sql, [])?;
    }
    Ok(())
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct State {
    cache: HashMap<AccountId, CachedProfile>,
    refresh_relays: BTreeSet<Relay>,
    checks: BTreeMap<ContactId, RefreshCheck>,
}

impl State {
    pub fn cached(&self, account: AccountId) -> Option<&CachedProfile> {
        self.cache.get(&account)
    }

    pub fn refresh_relays(&self) -> &BTreeSet<Relay> {
        &self.refresh_relays
    }

    pub fn check(&self, contact: ContactId) -> Option<&RefreshCheck> {
        self.checks.get(&contact)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedProfile {
    metadata: Metadata,
    fetched_at: Timestamp,
}

impl CachedProfile {
    pub fn new(metadata: Metadata, fetched_at: Timestamp) -> Result<Self> {
        ensure!(
            metadata.created_at() <= fetched_at,
            "profile created after fetch"
        );
        seconds(fetched_at).context("invalid profile fetch time")?;
        Ok(Self {
            metadata,
            fetched_at,
        })
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }
    pub fn fetched_at(&self) -> Timestamp {
        self.fetched_at
    }

    pub(super) fn save_for(
        &self,
        db: &Connection,
        current: &Snapshot,
        account: AccountId,
    ) -> Result<()> {
        ensure!(
            self.metadata.account() == account,
            "profile belongs to another account"
        );
        self.save(db, current)
    }

    pub(super) fn save(&self, db: &Connection, current: &Snapshot) -> Result<()> {
        let profile = &self.metadata;
        if let Some(previous) = current.profiles.cached(profile.account()) {
            ensure!(
                self.fetched_at >= previous.fetched_at
                    && (profile.id() == previous.metadata.id()
                        || profile.created_at() > previous.metadata.created_at()),
                "profile conflicts with current cache or predates it"
            );
        }
        db.execute(
            "INSERT INTO profiles(account,name,display_name,event_id,created_at,fetched_at,event)
             VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(account) DO UPDATE SET name=excluded.name,display_name=excluded.display_name,
             event_id=excluded.event_id,created_at=excluded.created_at,fetched_at=excluded.fetched_at,event=excluded.event",
            params![profile.account().npub(),profile.name(),profile.display_name(),profile.id().to_hex(),
                seconds(profile.created_at())?,seconds(self.fetched_at)?,profile.json()],
        )?;
        Ok(())
    }
}

fn active(snapshot: &Snapshot, account: AccountId) -> bool {
    snapshot
        .approval(account)
        .is_some_and(|approval| !approval.active().is_empty())
}

fn check_account(snapshot: &Snapshot, account: AccountId) -> Result<()> {
    ensure!(
        !matches!(snapshot.local.role(), Role::Pending(_))
            && (account == snapshot.local.account() || active(snapshot, account)),
        "profile requires established self or an active verified contact"
    );
    Ok(())
}

pub(super) fn read(db: &Connection, snapshot: &Snapshot) -> Result<State> {
    let mut state = State::default();
    let mut statement = db.prepare(
        "SELECT account,name,display_name,event_id,created_at,fetched_at,event FROM profiles",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let account = AccountId::parse_npub(row.get_ref(0)?.as_str()?)?;
        check_account(snapshot, account)?;
        let metadata = Metadata::parse(account, row.get_ref(6)?.as_str()?)?;
        ensure!(
            metadata.name() == row.get_ref(1)?.as_str_or_null()?
                && metadata.display_name() == row.get_ref(2)?.as_str_or_null()?
                && metadata.id().to_hex() == row.get_ref(3)?.as_str()?
                && metadata.created_at() == Timestamp::try_from(row.get::<_, i64>(4)?)?,
            "stored profile fields disagree with signed event"
        );
        let fetched_at = Timestamp::try_from(row.get::<_, i64>(5)?)?;
        state
            .cache
            .insert(account, CachedProfile::new(metadata, fetched_at)?);
    }
    state.read_refresh(db, snapshot)?;
    ensure!(
        !matches!(snapshot.local.role(), Role::Pending(_)) || state == State::default(),
        "pending profile cannot retain cached profiles or refresh decisions"
    );
    Ok(state)
}

impl Repository {
    pub fn cache_profile(
        &mut self,
        expected: &Snapshot,
        profile: &CachedProfile,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile decisions changed before caching"
            );
            check_account(current, profile.metadata().account())?;
            profile.save(db, current)
        })
    }
}
