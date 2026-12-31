//! Shared invitation workflows. Inspection never opens a local profile.
//! Mutations hold a profile lock from bootstrap through durable commit.

use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;

use super::exclusive_identity;
use crate::{
    cli::{DeviceCommand, InviteCommand},
    domain::identity::AccountId,
    invitation::{Change, MAX_EVENT_BYTES, VerifiedInvitation, canonical_peer, request::Request},
    network::identity::{peer_id_from_secret, restore_secret},
    storage::{
        account::{self, Authority, Identity},
        friends::FriendRepository,
        sync_public_parent, write_public,
    },
};

const APPROVAL_NOTICE: &str =
    "Accepting a new roster approves every active device, including locally removed devices.";

pub(super) fn run(command: InviteCommand) -> Result<()> {
    match command {
        InviteCommand::Create => update_owner(Change::Renew),
        InviteCommand::Inspect => inspect(VerifiedInvitation::read(std::io::stdin().lock())?),
        InviteCommand::Accept { expected_npub } => {
            let expected = AccountId::parse_npub(&expected_npub)?;
            accept(VerifiedInvitation::read(std::io::stdin().lock())?, expected)
        }
    }
}

pub(super) fn inspect(invitation: VerifiedInvitation) -> Result<()> {
    invitation.check_window(Timestamp::now())?;
    let mut output = std::io::stdout().lock();
    writeln!(output, "Account: {}", invitation.account().npub())?;
    show_devices(&invitation, &mut output)?;
    writeln!(output, "Revision: {}", invitation.revision())?;
    writeln!(output, "Issued: {}", invitation.revision())?;
    writeln!(output, "Expires: {}", invitation.expires_at())?;
    writeln!(output, "{APPROVAL_NOTICE}")?;
    output
        .flush()
        .context("could not write inspection report")?;
    Ok(())
}

pub(super) fn accept(invitation: VerifiedInvitation, expected: AccountId) -> Result<()> {
    let invitation = invitation.confirm(expected, Timestamp::now())?;
    let (_lock, directory, identity) = exclusive_identity()?;
    let own_peer = peer_id_from_secret(&restore_secret(identity.device.as_ref())?);
    FriendRepository::new(&directory, identity.account_id, own_peer).accept(
        invitation,
        |updated, restored| {
            let mut output = std::io::stderr().lock();
            writeln!(output, "{APPROVAL_NOTICE}")?;
            show_devices(updated, &mut output)?;
            for peer in restored {
                writeln!(
                    output,
                    "Restoring locally removed device: {}",
                    peer.as_str()
                )?;
            }
            output.flush()?;
            Ok(())
        },
    )?;
    let mut output = std::io::stdout().lock();
    writeln!(output, "Approved {}", expected.npub())
        .and_then(|()| output.flush())
        .with_context(|| {
            format!(
                "approved {} but could not write confirmation",
                expected.npub()
            )
        })
}

pub(super) fn devices(command: DeviceCommand) -> Result<()> {
    match command {
        DeviceCommand::Request { owner_npub } => {
            let owner = AccountId::parse_npub(&owner_npub)?;
            let (_lock, directory, profile) = super::exclusive_profile()?;
            let (peer, request) = account::request(profile, &directory, owner)?;
            writeln!(std::io::stderr().lock(), "Device: {}", peer.as_str())?;
            writeln!(std::io::stdout().lock(), "{request}")?;
        }
        DeviceCommand::Approve { expected_peer } => {
            let expected = canonical_peer(&expected_peer)?;
            let request = Request::read(std::io::stdin().lock(), &expected)?;
            return update_owner(Change::Approve(request));
        }
        DeviceCommand::Revoke { peer } => {
            return update_owner(Change::Revoke(canonical_peer(&peer)?));
        }
        DeviceCommand::Link { owner_npub } => {
            let owner = AccountId::parse_npub(&owner_npub)?;
            let invitation = VerifiedInvitation::read(std::io::stdin().lock())?
                .confirm(owner, Timestamp::now())?;
            let (_lock, directory, profile) = super::exclusive_profile()?;
            account::link(profile, &directory, invitation)?;
            println!("Linked {}", owner.npub());
        }
        DeviceCommand::List => {
            let (_lock, directory, identity) = exclusive_identity()?;
            let device = restore_secret(identity.device.as_ref())?;
            let roster = match &identity.authority {
                Authority::Owner(_) => load_roster(&directory, &identity, &device)?,
                Authority::Linked(event) => Some((**event).clone()),
            };
            println!("Account: {}", identity.account_id.npub());
            println!("Public key (hex): {}", identity.account_id.hex());
            if let Some(roster) = roster {
                show_devices(&roster, std::io::stdout().lock())?;
                println!("Revision: {}", roster.revision());
            } else {
                println!("Primary: {}", peer_id_from_secret(&device).as_str());
            }
        }
    }
    Ok(())
}

fn update_owner(change: Change) -> Result<()> {
    let (_lock, directory, identity) = exclusive_identity()?;
    let invitation = issue(&directory, &identity, change, Timestamp::now())?;
    println!("{}", invitation.json());
    Ok(())
}

fn show_devices(invitation: &VerifiedInvitation, mut output: impl Write) -> Result<()> {
    writeln!(output, "Primary: {}", invitation.primary().as_str())?;
    for peer in &invitation.peers()[1..] {
        writeln!(output, "Secondary: {}", peer.as_str())?;
    }
    for peer in invitation.revoked() {
        writeln!(output, "Revoked: {}", peer.as_str())?;
    }
    Ok(())
}

fn load_roster(
    directory: &Path,
    identity: &Identity,
    device: &iroh::SecretKey,
) -> Result<Option<VerifiedInvitation>> {
    let path = directory.join(account::ROSTER);
    match File::open(&path) {
        Ok(file) => {
            let mut json = String::new();
            file.take((MAX_EVENT_BYTES + 1) as u64)
                .read_to_string(&mut json)
                .context("could not read roster.json")?;
            let previous = VerifiedInvitation::parse(&json).context("invalid roster.json")?;
            ensure!(
                previous.account() == identity.account_id
                    && previous.primary() == &peer_id_from_secret(device),
                "roster.json does not match local account and device"
            );
            Ok(Some(previous))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("could not open roster.json"),
    }
}

pub(super) fn issue(
    directory: &Path,
    identity: &Identity,
    change: Change,
    mut now: Timestamp,
) -> Result<VerifiedInvitation> {
    let signer = identity.authority.signer()?;
    let device = restore_secret(identity.device.as_ref())?;
    let path = directory.join(account::ROSTER);
    let previous = load_roster(directory, identity, &device)?;
    if let Some(previous) = &previous {
        ensure!(
            previous.revision() <= now.as_secs(),
            "clock precedes the last signed roster"
        );
        if previous.revision() == now.as_secs() {
            if matches!(change, Change::Renew) {
                sync_public_parent(&path).context("could not confirm durability of roster.json")?;
                return Ok(previous.clone());
            }
            // Nostr orders addressable events by whole seconds. A mutation
            // must strictly advance the timestamp without signing future events.
            std::thread::sleep(std::time::Duration::from_secs(1));
            now = Timestamp::now();
            ensure!(
                now.as_secs() > previous.revision(),
                "clock did not advance after roster issuance"
            );
        }
    }
    let invitation = VerifiedInvitation::update(signer, &device, previous.as_ref(), change, now)?;
    write_public(&path, invitation.json().as_bytes()).context("could not store roster.json")?;
    Ok(invitation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{StorageProfile, account};
    use zeroize::Zeroizing;

    #[test]
    fn reissue_survives_restart_and_refuses_rollback_or_corruption() {
        let home = tempfile::tempdir().unwrap();
        let launch = |seconds| {
            let identity = account::bootstrap(StorageProfile::DevFile, home.path(), || {
                Zeroizing::new(iroh::SecretKey::generate().to_bytes())
            })
            .unwrap();
            issue(
                home.path(),
                &identity,
                Change::Renew,
                Timestamp::from_secs(seconds),
            )
        };
        let first = launch(100).unwrap();
        assert_eq!(launch(100).unwrap().json(), first.json());
        assert!(launch(99).is_err());
        assert_eq!(launch(101).unwrap().revision(), 101);
        let path = home.path().join("roster.json");
        std::fs::write(&path, "{").unwrap();
        assert!(launch(102).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{");
    }
}
