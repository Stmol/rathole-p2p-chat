//! Read-only legacy approval decoding. The migration coordinator validates
//! paths and holds both locks. Expired signed events remain authoritative
//! history and a local decision may only remove members in signed order.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};

use super::{
    contacts_toml,
    sqlite::{self, LocalIdentity, Projection, Role},
};
use crate::{
    domain::identity::PeerId, invitation::VerifiedInvitation,
    network::identity::peer_id_to_endpoint_id,
};

const VERSION: u8 = 2;
pub(super) const MAX_RECORDS: usize = 256;
pub(super) const MAX_ACTIVE_DEVICES: usize = 256;
pub(super) const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document<T = Vec<PeerId>> {
    version: u8,
    friends: Vec<Approval<T>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval<T = Vec<PeerId>> {
    #[serde(serialize_with = "encode_event", deserialize_with = "verify_event")]
    event: VerifiedInvitation,
    active: T,
}

fn encode_event<S: Serializer>(
    event: &VerifiedInvitation,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&event.json())
}

fn verify_event<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<VerifiedInvitation, D::Error> {
    let json = String::deserialize(deserializer)?;
    VerifiedInvitation::parse(&json).map_err(serde::de::Error::custom)
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|error| {
        anyhow::anyhow!(
            "invalid friends.json or signed evidence at line {}, column {}",
            error.line(),
            error.column()
        )
    })
}

impl<T: DeserializeOwned + Serialize> Document<T> {
    fn canonical(bytes: &[u8]) -> Result<Self> {
        let document: Self = decode(bytes)?;
        ensure!(
            document.friends.len() <= MAX_RECORDS,
            "friends.json exceeds {MAX_RECORDS} records"
        );
        ensure!(
            serde_json::to_vec(&document)? == bytes,
            "noncanonical friends.json"
        );
        Ok(document)
    }
}

impl Document {
    fn parse(bytes: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Header {
            version: u8,
        }
        match decode::<Header>(bytes)?.version {
            VERSION => Self::canonical(bytes),
            1 => {
                let old = Document::<bool>::canonical(bytes)?;
                let mut friends = Vec::with_capacity(old.friends.len());
                for approval in old.friends {
                    let event = approval.event;
                    ensure!(
                        event.peers().len() == 1 && event.revoked().is_empty(),
                        "multi-device evidence in v1 friends.json"
                    );
                    let active = if approval.active {
                        event.peers().to_vec()
                    } else {
                        Vec::new()
                    };
                    friends.push(Approval { event, active });
                }
                Ok(Self {
                    version: VERSION,
                    friends,
                })
            }
            version => anyhow::bail!("unsupported friends.json version {version}"),
        }
    }
}

fn document(path: &Path) -> Result<Document> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(Document {
                version: VERSION,
                friends: Vec::new(),
            });
        }
        Err(error) => return Err(error).context("could not open friends.json"),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("could not read friends.json")?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "friends.json exceeds {MAX_BYTES} bytes"
    );
    Document::parse(&bytes)
}

/// Parse v1 peer spellings before comparing owners. The canonical order
/// matches a fresh database read so migration can compare complete decisions.
pub(super) fn legacy_snapshot(directory: &Path, local: LocalIdentity) -> Result<Projection> {
    let mut devices = Vec::new();
    let mut endpoints = HashSet::from([peer_id_to_endpoint_id(local.peer())?]);
    for contact in contacts_toml::load(&directory.join("contacts.toml"))? {
        let endpoint = peer_id_to_endpoint_id(contact.peer_id())?;
        ensure!(
            endpoints.insert(endpoint),
            "local or duplicate device in contacts.toml"
        );
        devices.push(PeerId::from_canonical(endpoint.to_string()));
    }
    let mut approvals = Vec::new();
    let mut accounts = HashSet::from([local.account()]);
    let mut active_count = 0;
    for Approval { event, active } in document(&directory.join("friends.json"))?.friends {
        ensure!(
            accounts.insert(event.account()),
            "local or duplicate account in friends.json"
        );
        ensure!(
            !event.peers().contains(local.peer()),
            "local device in friends.json"
        );
        active_count += active.len();
        ensure!(
            active_count <= MAX_ACTIVE_DEVICES,
            "friends.json exceeds {MAX_ACTIVE_DEVICES} active devices"
        );
        let mut signed = event.peers().iter();
        for peer in &active {
            ensure!(
                signed.any(|candidate| candidate == peer),
                "invalid or out-of-order local approval in friends.json"
            );
            ensure!(
                endpoints.insert(peer_id_to_endpoint_id(peer)?),
                "invited device already belongs to a contact"
            );
        }
        approvals.push(sqlite::Approval { event, active });
    }
    ensure!(
        !matches!(local.role(), Role::Pending(_)) || (devices.is_empty() && approvals.is_empty()),
        "pending identity with legacy contacts"
    );
    devices.sort();
    approvals.sort_by_cached_key(|row| row.account().npub());
    Ok(Projection {
        local,
        devices,
        approvals,
    })
}

#[cfg(test)]
mod tests;
