//! Reconstruct one verified view inside the caller's transaction. No stored
//! association alone proves membership, even when its foreign key is valid.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result, ensure};
use rusqlite::Connection;

use super::{
    Approval, LocalIdentity, Projection, Role, Snapshot, discovery, ownership, profiles, schema,
};
use crate::{
    domain::contact::{Alias, ContactId, ContactKind, Grant, GrantId, LocalContact},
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
    let role = row.get_ref(3)?.as_str()?;
    let proof = row.get::<_, Option<String>>(4).map_err(|error| {
        let error = anyhow::Error::from(error);
        if role == "owner" {
            error.context(crate::storage::ProfileIssue::OwnerRoster)
        } else {
            error
        }
    })?;
    let role = match role {
        "owner" => Role::Owner(proof),
        "pending" => Role::Pending(proof.context("missing pending request")?),
        "linked" => Role::Linked(proof.context("missing linked roster")?),
        _ => anyhow::bail!("unknown local SQLite role"),
    };
    ensure!(rows.next()?.is_none(), "multiple local SQLite identities");
    LocalIdentity::new(account, peer, role)
}

pub(super) fn read_v1(db: &Connection) -> Result<Projection> {
    schema::verify_v1(db)?;
    projection(db, "SELECT peer, account FROM grants ORDER BY peer")
}

fn projection(db: &Connection, grants_query: &str) -> Result<Projection> {
    let local = identity(db)?;
    let mut devices = Vec::new();
    let mut grants = HashMap::new();
    let mut statement = db.prepare(grants_query)?;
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
    Ok(Projection {
        local,
        devices,
        approvals,
    })
}

pub(super) fn read(db: &Connection) -> Result<Snapshot> {
    schema::verify(db)?;
    let mut snapshot = named_contacts(db)?;
    snapshot.discovery = discovery::read(db, &snapshot)?;
    snapshot.profiles = profiles::read(db, &snapshot)?;
    Ok(snapshot)
}

pub(super) fn read_v4(db: &Connection) -> Result<Snapshot> {
    schema::verify_v4(db)?;
    let mut snapshot = named_contacts(db)?;
    snapshot.discovery = discovery::read_legacy(db, &snapshot)?;
    Ok(snapshot)
}

fn named_contacts(db: &Connection) -> Result<Snapshot> {
    let mut snapshot = contacts(db)?;
    let text: Option<String> =
        db.query_row("SELECT display_name FROM local WHERE id=1", [], |row| {
            row.get(0)
        })?;
    if let Some(text) = text {
        let name = Alias::new(text)?;
        check_name(&name, &snapshot.local)?;
        snapshot.display_name = Some(name);
    }
    Ok(snapshot)
}

pub(super) fn check_name(name: &Alias, local: &LocalIdentity) -> Result<()> {
    ensure!(
        !matches!(local.role(), Role::Pending(_)),
        "pending device cannot have a display name"
    );
    ensure!(
        !crate::domain::profile::contains_secret(name.as_str()),
        "unsafe display name"
    );
    Ok(())
}

pub(super) fn read_v3(db: &Connection) -> Result<Snapshot> {
    schema::verify_v3(db)?;
    let mut snapshot = contacts(db)?;
    snapshot.discovery = discovery::read_legacy(db, &snapshot)?;
    Ok(snapshot)
}

pub(super) fn read_v2(db: &Connection) -> Result<Snapshot> {
    schema::verify_v2(db)?;
    contacts(db)
}

fn contacts(db: &Connection) -> Result<Snapshot> {
    let Projection {
        local,
        devices,
        approvals,
    } = projection(
        db,
        "SELECT g.peer, c.account FROM grants g JOIN contacts c ON c.id=g.contact ORDER BY g.peer",
    )?;
    let counters: (i64, i64) = db
        .query_row(
            "SELECT contact, grant FROM counters WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .context("missing SQLite allocation counters")?;
    ensure!(
        counters.0 >= 0 && counters.1 >= 0,
        "negative SQLite allocation counters {counters:?}"
    );
    ensure!(
        !matches!(local.role, Role::Pending(_)) || counters == (0, 0),
        "pending SQLite identity cannot have grant history"
    );
    let mut identities = BTreeMap::new();
    let mut permissions = BTreeMap::new();
    let mut accounts: HashSet<_> = approvals.iter().map(Approval::account).collect();
    let mut statement = db.prepare(
        "SELECT c.id,c.alias,c.account,g.peer,g.id
        FROM contacts c LEFT JOIN grants g ON c.id=g.contact",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let contact = ContactId::new(row.get(0)?)?;
        ensure!(
            contact.get() <= counters.0,
            "contact {} exceeds counter {}",
            contact.get(),
            counters.0
        );
        let peer = row
            .get_ref(3)?
            .as_str_or_null()?
            .map(canonical_peer)
            .transpose()?;
        if let std::collections::btree_map::Entry::Vacant(slot) = identities.entry(contact) {
            let alias = row
                .get::<_, Option<String>>(1)?
                .map(Alias::new)
                .transpose()?;
            let kind = if let Some(npub) = row.get_ref(2)?.as_str_or_null()? {
                let account = AccountId::parse_npub(npub)?;
                ensure!(
                    accounts.remove(&account),
                    "invalid account on contact {}",
                    contact.get()
                );
                ContactKind::Verified(account)
            } else {
                ContactKind::Device(peer.clone().context("independent contact without grant")?)
            };
            slot.insert(LocalContact {
                id: contact,
                alias,
                kind,
            });
        } else {
            ensure!(
                row.get_ref(2)?.as_str_or_null()?.is_some(),
                "independent contact {} has multiple grants",
                contact.get()
            );
        }
        if let Some(peer) = peer {
            let id = GrantId::new(row.get(4)?)?;
            ensure!(
                id.get() <= counters.1,
                "grant {} exceeds counter {}",
                id.get(),
                counters.1
            );
            permissions.insert(peer, Grant { id, contact });
        }
    }
    ensure!(
        accounts.is_empty(),
        "SQLite approval without verified contact"
    );
    Ok(Snapshot {
        local,
        display_name: None,
        devices,
        approvals,
        identities,
        permissions,
        counters,
        discovery: discovery::State::default(),
        profiles: profiles::State::default(),
    })
}

/// Contact order follows the canonical account then device lists. Grant
/// order depends only on the canonical peer, never hash iteration or role.
pub(super) fn populate(db: &Connection, source: &Projection) -> Result<Snapshot> {
    db.execute("INSERT INTO counters(id,contact,grant) VALUES(1,0,0)", [])?;
    let mut grants = BTreeMap::new();
    for row in &source.approvals {
        ownership::save_event(db, &row.event)?;
        let contact = ownership::insert_contact(db, Some(row.account()))?;
        for peer in row.active() {
            ensure!(
                grants.insert(peer, contact).is_none(),
                "duplicate legacy grant"
            );
        }
    }
    for peer in &source.devices {
        let contact = ownership::insert_contact(db, None)?;
        ensure!(
            grants.insert(peer, contact).is_none(),
            "duplicate legacy grant"
        );
    }
    for (peer, contact) in grants {
        ownership::insert_grant(db, peer, contact)?;
    }
    let snapshot = read(db)?;
    ensure!(
        snapshot.projection() == *source,
        "initial SQLite decisions differ from source"
    );
    Ok(snapshot)
}
