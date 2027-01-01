use super::*;
use crate::{
    network::discovery::evidence::Evidence,
    storage::sqlite::{Edit, UncertainCommit},
};

fn review(
    book: &mut ContactBook,
    event: &VerifiedInvitation,
    binding: Option<Binding>,
) -> Box<Review> {
    let search = book
        .preview_search(
            binding
                .as_ref()
                .map_or(&event.account().npub(), |b| b.name.as_str()),
        )
        .unwrap();
    Box::new(Review {
        pinned: search.pinned_account(),
        request: search.request,
        expected: Box::new(book.current().unwrap().clone()),
        event: event.clone(),
        binding,
        profile: None,
    })
}

fn edit(book: &mut ContactBook, change: Edit) {
    book.offline(|db, current| db.apply(current, change))
        .unwrap();
}

#[test]
fn refusal_categories_and_stale_review_do_not_change_permissions() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let primary = iroh::SecretKey::generate();
    let secondary = iroh::SecretKey::generate();
    let keys = Keys::generate();
    let now = Timestamp::now();
    let event = test_roster(&keys, &[&primary, &secondary], &[], now.as_secs())
        .into_verified(now)
        .unwrap();
    let (identity, _) = account::bootstrap(StorageProfile::DevFile, &book.lock).unwrap();
    let own =
        VerifiedInvitation::issue(identity.authority.signer().unwrap(), &primary, now).unwrap();
    let refusal = |book: &mut ContactBook, event: &VerifiedInvitation| {
        ApprovalRefusal::classify(&review(book, event, None).decision().err().unwrap())
    };
    assert_eq!(refusal(&mut book, &own), ApprovalRefusal::Local);
    let secondary_id = event.peers()[1].clone();
    edit(&mut book, Edit::Add(secondary_id.clone()));
    let first = book.owner(&secondary_id).unwrap().unwrap();
    let link = ApprovalAction::Link(first.contact);
    let decision = |book: &mut ContactBook| review(book, &event, None).decision().unwrap();
    let unchanged = |result| assert!(matches!(result, Err(WriteFailure::Unchanged(_))));
    let prior = book.current().unwrap().clone();
    let mut redirected = review(&mut book, &event, None);
    redirected.pinned = Some(prior.local.account());
    unchanged(
        redirected
            .decision()
            .unwrap()
            .commit(&mut book, link, KeyConfirmation::Pinned),
    );
    unchanged(decision(&mut book).commit(&mut book, ApprovalAction::Add, KeyConfirmation::Pinned));
    unchanged(
        decision(&mut book).commit_at(&mut book, link, KeyConfirmation::Pinned, || {
            Timestamp::from_secs(event.expires_at())
        }),
    );
    let cancelled = decision(&mut book);
    book.cancel_lookup();
    unchanged(cancelled.commit(&mut book, link, KeyConfirmation::Pinned));
    let stale = decision(&mut book);
    configure(&mut book, &[]);
    unchanged(stale.commit(&mut book, link, KeyConfirmation::Pinned));
    assert_eq!(&prior, book.current().unwrap());
    let replaced = decision(&mut book);
    edit(&mut book, Edit::Remove(first.id));
    edit(&mut book, Edit::Add(secondary_id.clone()));
    let next = book.owner(&secondary_id).unwrap().unwrap();
    assert_ne!(next, first);
    unchanged(replaced.commit(&mut book, link, KeyConfirmation::Pinned));
    assert_eq!(book.owner(&secondary_id).unwrap(), Some(next));
    edit(&mut book, Edit::Add(event.primary().clone()));
    assert_eq!(refusal(&mut book, &event), ApprovalRefusal::Conflict);
    book.remove_contact(next.contact).unwrap();
    let foreign = test_roster(&Keys::generate(), &[&secondary], &[], now.as_secs());
    book.offline(|db, _| db.accept(foreign, |_, _| Ok(())))
        .unwrap();
    assert_eq!(refusal(&mut book, &event), ApprovalRefusal::Conflict);
}

#[test]
fn named_conversion_is_atomic_and_accepted_withdrawal_survives_restart() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let primary = iroh::SecretKey::generate();
    let secondary = iroh::SecretKey::generate();
    let keys = Keys::generate();
    let now = Timestamp::now();
    let event = test_roster(&keys, &[&primary, &secondary], &[], now.as_secs() - 2)
        .into_verified(now)
        .unwrap();
    let account = event.account();
    let secondary_id = event.peers()[1].clone();
    edit(&mut book, Edit::Add(secondary_id.clone()));
    let original = book.owner(&secondary_id).unwrap().unwrap();
    let link = ApprovalAction::Link(original.contact);
    let name = Identifier::parse("amy@example.test").unwrap();
    let profile = EventBuilder::new(Kind::Metadata, json!({"nip05":name.as_str()}).to_string())
        .finalize(&keys)
        .unwrap();
    let proof = Evidence::parse(account, &serde_json::to_string(&profile).unwrap()).unwrap();
    let binding = Binding {
        account,
        name,
        proof,
    };
    let prior = book.current().unwrap().clone();
    let compared = KeyConfirmation::Compared(account);
    for key in [
        KeyConfirmation::Pinned,
        KeyConfirmation::Compared(prior.local.account()),
    ] {
        let decision = review(&mut book, &event, Some(binding.clone()))
            .decision()
            .unwrap();
        assert_eq!(decision.preview().action, link);
        assert_eq!(
            decision.preview().devices[1].permission,
            Permission::Convert
        );
        assert!(matches!(
            decision.commit(&mut book, link, key),
            Err(WriteFailure::Unchanged(_))
        ));
    }
    // Fail after creating the new grants, before committing the address.
    let mut wrong = binding.clone();
    wrong.name = Identifier::parse("other@example.test").unwrap();
    let decision = review(&mut book, &event, Some(wrong)).decision().unwrap();
    assert!(matches!(
        decision.commit(&mut book, link, compared),
        Err(WriteFailure::Unchanged(_))
    ));
    assert_eq!(account::reopen(&book.lock).unwrap().load().unwrap(), prior);

    let decision = review(&mut book, &event, Some(binding.clone()))
        .decision()
        .unwrap();
    book.offline(|db, current| db.remember(current, account, std::slice::from_ref(&binding.proof)))
        .unwrap();
    assert!(matches!(
        decision.commit(&mut book, link, compared),
        Err(WriteFailure::Unchanged(_))
    ));
    assert_eq!(book.owner(&secondary_id).unwrap(), Some(original));
    review(&mut book, &event, Some(binding))
        .decision()
        .unwrap()
        .commit(&mut book, link, compared)
        .unwrap();
    drop(book);
    let mut book = open(&directory);
    assert_eq!(
        book.bound_name(original.contact).unwrap(),
        Some("amy@example.test")
    );
    let converted = book.owner(&secondary_id).unwrap().unwrap();
    assert_eq!(converted.contact, original.contact);
    assert_ne!(converted.id, original.id);
    let duplicate = review(&mut book, &event, None).decision().unwrap();
    assert_eq!(
        duplicate.preview().action,
        ApprovalAction::AlreadyAdded(original.contact)
    );
    duplicate
        .commit(
            &mut book,
            ApprovalAction::AlreadyAdded(original.contact),
            KeyConfirmation::Pinned,
        )
        .unwrap();
    assert_eq!(book.owner(&secondary_id).unwrap(), Some(converted));
    let primary_grant = book.owner(event.primary()).unwrap().unwrap();
    edit(&mut book, Edit::Remove(primary_grant.id));
    assert!(review(&mut book, &event, None).decision().is_err());
    let withdrawn = test_roster(
        &keys,
        &[&primary],
        std::slice::from_ref(&secondary_id),
        now.as_secs(),
    )
    .into_verified(now)
    .unwrap();
    let decision = review(&mut book, &withdrawn, None).decision().unwrap();
    assert_eq!(
        decision.preview().devices[0].permission,
        Permission::Restore
    );
    assert_eq!(decision.preview().devices[1].permission, Permission::Lose);
    let action = ApprovalAction::Update(original.contact);
    assert_eq!(decision.preview().action, action);
    let warning = book
        .write(|db, current| {
            let proposed = db.accept_reviewed(
                current,
                withdrawn.clone().confirm(account, now)?,
                action,
                None,
                None,
                || now,
            )?;
            Err(UncertainCommit {
                proposed,
                source: rusqlite::Error::InvalidQuery,
            }
            .into())
        })
        .unwrap();
    assert!(warning.is_some());
    drop(book);
    let mut book = open(&directory);
    assert_eq!(book.owner(&secondary_id).unwrap(), None);
    assert_ne!(
        book.owner(event.primary()).unwrap().unwrap().id,
        primary_grant.id
    );
    assert!(review(&mut book, &event, None).decision().is_err());
}
