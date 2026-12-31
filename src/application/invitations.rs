//! Offline invitation workflows. Inspection never opens a local profile.
//! Mutations hold a profile lock from bootstrap through durable commit.

use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;

use super::exclusive_identity;
use crate::{
    cli::InviteCommand,
    domain::identity::AccountId,
    invitation::{MAX_EVENT_BYTES, VerifiedInvitation},
    network::identity::{peer_id_from_secret, restore_secret},
    storage::{account::Identity, friends::FriendRepository, sync_public_parent, write_public},
};

pub(super) fn run(command: InviteCommand) -> Result<()> {
    match command {
        InviteCommand::Create => {
            let (_lock, directory, identity) = exclusive_identity()?;
            let invitation = issue(&directory, &identity, Timestamp::now())?;
            println!("{}", invitation.json());
        }
        InviteCommand::Inspect => {
            let invitation = VerifiedInvitation::read(std::io::stdin().lock())?;
            invitation.check_window(Timestamp::now())?;
            println!("Account: {}", invitation.account().npub());
            println!("Device: {}", invitation.peer().as_str());
            println!("Revision: {}", invitation.revision());
            println!("Issued: {}", invitation.revision());
            println!("Expires: {}", invitation.expires_at());
        }
        InviteCommand::Accept { expected_npub } => {
            let expected = AccountId::parse_npub(&expected_npub)?;
            let invitation = VerifiedInvitation::read(std::io::stdin().lock())?
                .confirm(expected, Timestamp::now())?;
            let (_lock, directory, identity) = exclusive_identity()?;
            let own_peer = peer_id_from_secret(&restore_secret(identity.device.as_ref())?);
            FriendRepository::new(&directory, identity.account_id, own_peer).accept(invitation)?;
            println!("Approved {}", expected.npub());
        }
    }
    Ok(())
}

fn issue(directory: &Path, identity: &Identity, now: Timestamp) -> Result<VerifiedInvitation> {
    let path = directory.join("roster.json");
    let device = restore_secret(identity.device.as_ref())?;
    match File::open(&path) {
        Ok(file) => {
            let mut json = String::new();
            file.take((MAX_EVENT_BYTES + 1) as u64)
                .read_to_string(&mut json)
                .context("could not read roster.json")?;
            let previous = VerifiedInvitation::parse(&json).context("invalid roster.json")?;
            ensure!(
                previous.account() == identity.account_id
                    && previous.peer() == &peer_id_from_secret(&device),
                "roster.json does not match local account and device"
            );
            ensure!(
                previous.revision() <= now.as_secs(),
                "clock precedes the last signed roster"
            );
            if previous.revision() == now.as_secs() {
                sync_public_parent(&path).context("could not confirm durability of roster.json")?;
                return Ok(previous);
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("could not open roster.json"),
    }
    let invitation = VerifiedInvitation::issue(&identity.signer, &device, now)?;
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
            issue(home.path(), &identity, Timestamp::from_secs(seconds))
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
