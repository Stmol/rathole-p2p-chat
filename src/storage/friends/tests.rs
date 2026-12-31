use std::fs;

use iroh::SecretKey;
use nostr::{key::Keys, types::Timestamp};

use super::*;
use crate::{
    domain::identity::AccountId,
    invitation::{test_invitation, test_roster},
    network::identity::peer_id_from_secret,
    storage::sqlite::Repository,
};

fn directory() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().unwrap()
}

fn local() -> LocalIdentity {
    LocalIdentity::new(
        AccountId::from_public_key(Keys::generate().public_key()).unwrap(),
        peer_id_from_secret(&SecretKey::generate()),
        Role::Owner(None),
    )
    .unwrap()
}

fn during_window() -> Timestamp {
    Timestamp::from_secs(12)
}

#[test]
fn v1_boolean_decisions_preserve_expired_history_and_prevent_replay() {
    let owner = Keys::generate();
    let device = SecretKey::generate();
    let event = test_invitation(&owner, &device, 10)
        .into_verified(during_window())
        .unwrap();
    for active in [true, false] {
        let dir = directory();
        let original = dir.path().join("friends.json");
        let bytes = serde_json::to_vec(&Document {
            version: 1,
            friends: vec![Approval {
                event: event.clone(),
                active,
            }],
        })
        .unwrap();
        fs::write(&original, &bytes).unwrap();
        let source = legacy_snapshot(dir.path(), local()).unwrap();
        assert_eq!(source.approvals[0].active().len(), usize::from(active));
        let path = dir.path().join("candidate.db");
        drop(Repository::import(&path, &source).unwrap());
        let mut repo = Repository::open(&path).unwrap();
        assert_eq!(repo.load().unwrap().projection(), source);
        assert!(Repository::import(&path, &source).is_err());
        assert_eq!(
            repo.accept_with_clock(
                test_invitation(&owner, &device, 10),
                during_window,
                |_, _| Ok(())
            )
            .is_ok(),
            active
        );
        repo.accept_with_clock(
            test_invitation(&owner, &device, 11),
            during_window,
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(repo.load().unwrap().approvals[0].revision(), 11);
        assert_eq!(fs::read(original).unwrap(), bytes);
    }
}

#[test]
fn v2_mixed_decisions_match_after_reopen_and_collisions_are_rejected() {
    let dir = directory();
    let identity = local();
    let primary = SecretKey::generate();
    let secondary = SecretKey::generate();
    let revoked = peer_id_from_secret(&SecretKey::generate());
    let event = test_roster(
        &Keys::generate(),
        &[&primary, &secondary],
        std::slice::from_ref(&revoked),
        10,
    )
    .into_verified(during_window())
    .unwrap();
    let other = test_invitation(&Keys::generate(), &SecretKey::generate(), 11)
        .into_verified(during_window())
        .unwrap();
    let active = peer_id_from_secret(&secondary);
    let mut document = Document {
        version: VERSION,
        friends: vec![
            Approval {
                event: event.clone(),
                active: vec![active.clone()],
            },
            Approval {
                event: other.clone(),
                active: Vec::new(),
            },
        ],
    };
    let friends = dir.path().join("friends.json");
    fs::write(&friends, serde_json::to_vec(&document).unwrap()).unwrap();
    let raw = peer_id_from_secret(&SecretKey::generate());
    let contacts = dir.path().join("contacts.toml");
    let device = |peer: &PeerId| {
        fs::write(
            &contacts,
            format!(
                "version = 1\n[[contacts]]\npeer_id = \"{}\"\n",
                data_encoding::BASE32_NOPAD
                    .encode(peer_id_to_endpoint_id(peer).unwrap().as_bytes())
            ),
        )
        .unwrap()
    };
    device(&raw);
    let source = legacy_snapshot(dir.path(), identity.clone()).unwrap();
    let path = dir.path().join("candidate.db");
    drop(Repository::import(&path, &source).unwrap());
    let reopened = Repository::open(&path).unwrap().load().unwrap();
    assert_eq!(reopened.projection(), source);
    assert_eq!(reopened.devices, [raw]);
    assert_eq!(reopened.contacts().len(), 2);
    let approved = reopened
        .approvals
        .iter()
        .find(|row| row.account() == event.account())
        .unwrap();
    assert_eq!(approved.event(), event.json());
    assert_eq!(approved.revoked(), [revoked]);
    assert_eq!(approved.active(), std::slice::from_ref(&active));
    assert!(
        reopened
            .approvals
            .iter()
            .any(|row| row.event() == other.json() && row.active().is_empty())
    );
    device(&active);
    assert!(legacy_snapshot(dir.path(), identity.clone()).is_err());
    fs::remove_file(contacts).unwrap();
    let primary = event.primary().clone();
    for invalid in [
        vec![primary.clone(), primary.clone()],
        vec![active, primary],
        vec![peer_id_from_secret(&SecretKey::generate())],
    ] {
        document.friends[0].active = invalid;
        fs::write(&friends, serde_json::to_vec(&document).unwrap()).unwrap();
        assert!(legacy_snapshot(dir.path(), identity.clone()).is_err());
    }
    let invalid = Document {
        version: 1,
        friends: vec![Approval {
            event,
            active: true,
        }],
    };
    fs::write(&friends, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(legacy_snapshot(dir.path(), identity).is_err());
}

#[test]
fn corrupted_or_oversized_storage_cannot_grant_access() {
    let dir = directory();
    let event = test_invitation(&Keys::generate(), &SecretKey::generate(), 1)
        .into_verified(during_window())
        .unwrap();
    let mut forged = event.event().clone();
    forged.sig = test_invitation(&Keys::generate(), &SecretKey::generate(), 2)
        .into_verified(during_window())
        .unwrap()
        .event()
        .sig;
    let corrupt = serde_json::json!({"version": VERSION, "friends":[{"event":serde_json::to_string(&forged).unwrap(), "active":[]}]});
    for bytes in [
        corrupt.to_string().into_bytes(),
        b"{".to_vec(),
        br#"{"version":3,"friends":[]}"#.to_vec(),
        br#"{"version":1,"friends":[],"unknown":true}"#.to_vec(),
        vec![b' '; usize::try_from(MAX_BYTES).unwrap() + 1],
    ] {
        fs::write(dir.path().join("friends.json"), bytes).unwrap();
        assert!(legacy_snapshot(dir.path(), local()).is_err());
    }
}
