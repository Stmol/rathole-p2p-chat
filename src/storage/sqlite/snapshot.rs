//! Reconstruct one verified view inside the caller's transaction. No stored
//! association alone proves membership, even when its foreign key is valid.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, ensure};
use rusqlite::Connection;

use super::{Approval, LocalIdentity, Role, Snapshot, schema};
use crate::{
    domain::identity::AccountId,
    invitation::{VerifiedInvitation, canonical_peer},
    storage::friends::{MAX_ACTIVE_DEVICES, MAX_RECORDS},
};

fn identity(db: &Connection) -> Result<LocalIdentity> {
    let mut statement = db.prepare("SELECT id, account, peer, role, proof FROM local")?;
    let mut rows = statement.query([])?;
    let row = rows.next()?.context("missing local SQLite identity")?;
    ensure!(
        row.get::<_, i64>(0)? == 1,
        "invalid local SQLite identity key"
    );
    let account = AccountId::parse_npub(row.get_ref(1)?.as_str()?)?;
    let peer = canonical_peer(row.get_ref(2)?.as_str()?)?;
    let proof = row.get::<_, Option<String>>(4)?;
    let role = match row.get_ref(3)?.as_str()? {
        "owner" => Role::Owner(proof),
        "pending" => Role::Pending(proof.context("missing pending request")?),
        "linked" => Role::Linked(proof.context("missing linked roster")?),
        _ => anyhow::bail!("unknown local SQLite role"),
    };
    ensure!(rows.next()?.is_none(), "multiple local SQLite identities");
    LocalIdentity::new(account, peer, role)
}

pub(super) fn read(db: &Connection) -> Result<Snapshot> {
    schema::verify(db)?;
    let local = identity(db)?;
    let mut devices = Vec::new();
    let mut grants = HashMap::new();
    let mut statement = db.prepare("SELECT peer, account FROM grants ORDER BY peer")?;
    let mut rows = statement.query([])?;
    let mut active_count = 0;
    while let Some(row) = rows.next()? {
        let peer = canonical_peer(row.get_ref(0)?.as_str()?)?;
        ensure!(peer != local.peer, "local endpoint in SQLite permissions");
        if let Some(npub) = row.get_ref(1)?.as_str_or_null()? {
            active_count += 1;
            ensure!(
                active_count <= MAX_ACTIVE_DEVICES,
                "SQLite exceeds {MAX_ACTIVE_DEVICES} active signed grants"
            );
            let account = AccountId::parse_npub(npub)?;
            grants
                .entry(account)
                .or_insert_with(HashSet::new)
                .insert(peer);
        } else {
            devices.push(peer);
        }
    }

    let mut approvals = Vec::new();
    let mut statement = db.prepare("SELECT account, event FROM approvals ORDER BY account")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        ensure!(
            approvals.len() < MAX_RECORDS,
            "SQLite exceeds {MAX_RECORDS} approvals"
        );
        let account = AccountId::parse_npub(row.get_ref(0)?.as_str()?)?;
        let event = VerifiedInvitation::parse(row.get_ref(1)?.as_str()?)?;
        ensure!(
            account == event.account(),
            "SQLite approval author mismatch"
        );
        ensure!(
            account != local.account && !event.peers().contains(&local.peer),
            "local account or device in SQLite approval"
        );
        let mut active = Vec::new();
        if let Some(mut pending) = grants.remove(&account) {
            active.extend(
                event
                    .peers()
                    .iter()
                    .filter(|peer| pending.remove(*peer))
                    .cloned(),
            );
            ensure!(pending.is_empty(), "SQLite grant outside signed membership");
        }
        approvals.push(Approval { event, active });
    }
    ensure!(grants.is_empty(), "SQLite grants without approvals");
    ensure!(
        !matches!(local.role, Role::Pending(_)) || (devices.is_empty() && approvals.is_empty()),
        "pending SQLite identity cannot have contacts or approvals"
    );
    Ok(Snapshot {
        local,
        devices,
        approvals,
    })
}
