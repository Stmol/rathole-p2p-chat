use super::*;
use crate::{
    invitation::test_roster, network::identity::peer_id_from_secret, storage::StorageProfile,
};
use iroh::SecretKey;
use nostr::key::Keys;

fn open(home: &tempfile::TempDir) -> ContactBook {
    let lock = ProfileLock::acquire(home.path()).unwrap();
    let (_, mut db) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    ContactBook::new(StorageProfile::DevFile, lock.into(), db.load().unwrap())
}

fn add(book: &mut ContactBook, key: &SecretKey) -> Grant {
    let peer = peer_id_from_secret(key);
    book.offline(|db, snapshot| db.apply(snapshot, Edit::Add(peer.clone())))
        .unwrap();
    book.owner(&peer).unwrap().unwrap()
}

#[test]
fn explicit_conversion_keeps_local_identity_and_never_resurrects_withdrawn_grants() {
    let keys = Keys::generate();
    let primary = SecretKey::generate();
    let secondary = SecretKey::generate();
    let peer = peer_id_from_secret(&secondary);
    let primary_peer = peer_id_from_secret(&primary);
    let now = Timestamp::now();
    let event = test_roster(&keys, &[&primary, &secondary], &[], now.as_secs() - 1)
        .into_verified(now)
        .unwrap();
    for device in [&primary, &secondary] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let prior = add(&mut book, device);
        let alias = Alias::new("Alice".to_owned()).unwrap();
        book.rename(prior.contact, alias.clone()).unwrap();
        let expected = book.current().unwrap().clone();
        let review = book
            .review_conversion(event.account(), &event.json())
            .unwrap();
        assert_eq!(review.npub(), event.account().npub());
        assert_eq!(review.event_id(), event.event_id());
        assert_eq!(review.peer(), &peer_id_from_secret(device));
        assert_eq!(review.grant(), prior);
        assert_eq!(review.contact().id, prior.contact);
        assert_eq!(review.devices(), event.peers());
        assert!(review.withdrawn().is_empty());
        assert_eq!(review.additional_permissions().count(), 1);
        drop(review);
        assert_eq!(
            account::reopen(&book.lock).unwrap().load().unwrap(),
            expected
        );
        book.review_conversion(event.account(), &event.json())
            .unwrap()
            .confirm()
            .unwrap();
        drop(book);
        let mut book = open(&home);
        let signed = book.owner(&peer).unwrap().unwrap();
        assert_eq!(signed.contact, prior.contact);
        assert_ne!(signed.id, prior.id);
        assert_eq!(
            book.contact(prior.contact).unwrap().unwrap().alias,
            Some(alias)
        );
        let active = book.owner(&primary_peer).unwrap().unwrap();
        assert_eq!(active.contact, prior.contact);
        assert_ne!(active.id, prior.id);
        book.clear_alias(prior.contact).unwrap();
        assert_eq!(book.owner(&peer).unwrap(), Some(signed));
        assert_eq!(book.contact(prior.contact).unwrap().unwrap().alias, None);
        let mut db = account::reopen(&book.lock).unwrap();
        db.accept(
            test_roster(
                &keys,
                &[&primary],
                std::slice::from_ref(&peer),
                now.as_secs(),
            ),
            |_, _| Ok(()),
        )
        .unwrap();
        assert!(
            db.accept(
                event.clone().confirm(event.account(), now).unwrap(),
                |_, _| Ok(())
            )
            .is_err()
        );
        drop(db);
        drop(book);
        let book = open(&home);
        assert!(book.owner(&peer).unwrap().is_none());
        assert_eq!(book.owner(&primary_peer).unwrap(), Some(active));
    }
}

#[test]
fn expired_or_replaced_review_cannot_transfer_authority() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let primary = SecretKey::generate();
    let prior = add(&mut book, &primary);
    let now = Timestamp::now();
    let event = test_roster(&Keys::generate(), &[&primary], &[], now.as_secs())
        .into_verified(now)
        .unwrap();
    let other = book.current().unwrap().local.account();
    assert!(book.review_conversion(other, &event.json()).is_err());
    let mut changed: serde_json::Value = serde_json::from_str(&event.json()).unwrap();
    changed["content"] = serde_json::Value::String("{}".to_owned());
    assert!(
        book.review_conversion(event.account(), &changed.to_string())
            .is_err()
    );
    let review = book
        .review_conversion(event.account(), &event.json())
        .unwrap();
    assert!(
        review
            .confirm_at(|| Timestamp::from_secs(event.expires_at() + 1))
            .is_err()
    );

    let mut db = account::reopen(&book.lock).unwrap();
    assert_eq!(&db.load().unwrap(), book.current().unwrap());
    let expected = book.current().unwrap().clone();
    let review = book
        .review_conversion(event.account(), &event.json())
        .unwrap();
    let removed = db.apply(&expected, Edit::Remove(prior.id)).unwrap();
    let regranted = db
        .apply(&removed, Edit::Add(event.primary().clone()))
        .unwrap();
    assert!(review.confirm().is_err());
    assert!(book.owner(event.primary()).is_err());
    assert!(book.contact(prior.contact).is_err());
    assert!(
        book.review_conversion(event.account(), &event.json())
            .is_err()
    );
    assert!(book.clear_alias(prior.contact).is_err());
    assert_eq!(db.load().unwrap(), regranted);
    assert_ne!(regranted.owner(event.primary()).unwrap().id, prior.id);
    drop(db);
    drop(book);
    let reopened = open(&home);
    assert_eq!(
        reopened.owner(event.primary()).unwrap(),
        regranted.owner(event.primary())
    );
}

#[test]
fn conversion_rejects_merges_withdrawn_only_matches_and_self_approval() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let primary = SecretKey::generate();
    let second = SecretKey::generate();
    let second_id = peer_id_from_secret(&second);
    let keys = Keys::generate();
    let now = Timestamp::now();
    let event = test_roster(&keys, &[&primary, &second], &[], now.as_secs())
        .into_verified(now)
        .unwrap();
    let withdrawn = test_roster(
        &keys,
        &[&primary],
        std::slice::from_ref(&second_id),
        now.as_secs(),
    )
    .into_verified(now)
    .unwrap();
    let independent = add(&mut book, &second);
    assert!(
        book.review_conversion(event.account(), &withdrawn.json())
            .is_err()
    );
    add(&mut book, &primary);
    assert!(
        book.review_conversion(event.account(), &event.json())
            .is_err()
    );
    book.remove_contact(independent.contact).unwrap();
    let competing = test_roster(&Keys::generate(), &[&second], &[], now.as_secs());
    book.offline(|db, _| db.accept(competing, |_, _| Ok(())))
        .unwrap();
    assert!(
        book.review_conversion(event.account(), &event.json())
            .is_err()
    );
    let owner = book.owner(&second_id).unwrap().unwrap().contact;
    book.remove_contact(owner).unwrap();
    let mut db = account::reopen(&book.lock).unwrap();
    let accepted = test_roster(&keys, &[&second], &[], now.as_secs() - 1);
    book.offline(|db, _| db.accept(accepted, |_, _| Ok(())))
        .unwrap();
    book.remove_contact(book.owner(&second_id).unwrap().unwrap().contact)
        .unwrap();
    assert!(
        book.review_conversion(event.account(), &event.json())
            .is_err()
    );
    assert_eq!(&db.load().unwrap(), book.current().unwrap());

    let (identity, _) = account::bootstrap(StorageProfile::DevFile, &book.lock).unwrap();
    let own = test_roster(
        identity.authority.signer().unwrap(),
        &[&primary],
        &[],
        now.as_secs(),
    )
    .into_verified(now)
    .unwrap();
    assert!(book.review_conversion(own.account(), &own.json()).is_err());
    assert_eq!(&db.load().unwrap(), book.current().unwrap());
}

#[test]
fn ambiguous_commit_requires_an_exact_match_including_retired_grant_ids() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let peer = peer_id_from_secret(&SecretKey::generate());
    let uncertain = |proposed| {
        anyhow::Error::new(UncertainCommit {
            proposed,
            source: rusqlite::Error::InvalidQuery,
        })
    };
    let warning = book
        .write(|db, expected| {
            let committed = db.apply(expected, Edit::Add(peer.clone()))?;
            Err(uncertain(committed))
        })
        .unwrap();
    assert!(warning.is_some());
    let grant = book.owner(&peer).unwrap().unwrap();
    let result = book.write(|db, expected| {
        let removed = db.apply(expected, Edit::Remove(grant.id))?;
        let replaced = db.apply(&removed, Edit::Add(peer.clone()))?;
        assert_eq!(expected.devices, replaced.devices);
        assert_ne!(expected.owner(&peer), replaced.owner(&peer));
        Err(uncertain(removed))
    });
    assert!(matches!(result, Err(WriteFailure::Stop(_))));
    assert!(book.owner(&peer).is_err());
}
