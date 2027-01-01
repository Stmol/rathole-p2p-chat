use super::*;
use crate::domain::contact::Alias;

#[tokio::test]
async fn stale_unsafe_and_incomplete_names_never_block_a_valid_roster_or_replace_the_cache() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&listener]);
    let keys = Keys::generate();
    let roster =
        VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), Timestamp::now()).unwrap();
    let key = roster.account();
    let signed = |at, body: Value| {
        EventBuilder::new(Kind::Metadata, body.to_string())
            .custom_created_at(Timestamp::from_secs(at))
            .finalize(&keys)
            .unwrap()
    };
    let initial = signed(100, json!({"display_name": "Алиса"}));
    for approve in [false, true] {
        let request = book.preview_search(&key.npub()).unwrap();
        let (reply, ()) = tokio::join!(
            request.run(None),
            RequestSocket::pair(&listener, roster.event(), true, Some((&initial, true)))
        );
        let Outcome::Search(Ok(review)) = reply.unwrap().apply(&mut book).unwrap().outcome else {
            panic!("expected direct review");
        };
        let decision = review.decision().unwrap();
        assert_eq!(
            decision.preview().public_name.as_ref().map(Alias::as_str),
            Some("Алиса")
        );
        assert!(book.current().unwrap().profiles.cached(key).is_none());
        if approve {
            decision
                .commit(&mut book, ApprovalAction::Add, KeyConfirmation::Pinned)
                .unwrap();
        } else {
            book.cancel_lookup();
            assert!(matches!(
                decision.commit(&mut book, ApprovalAction::Add, KeyConfirmation::Pinned),
                Err(WriteFailure::Unchanged(_))
            ));
            assert_eq!(book.current().unwrap().grants().count(), 0);
        }
    }
    let grant = book.owner(roster.primary()).unwrap().unwrap();
    book.rename(grant.contact, Alias::new("Private".into()).unwrap())
        .unwrap();
    for (profile, complete) in [
        (signed(99, json!({"name":"stale"})), true),
        (signed(101, json!({"name":"unconfirmed"})), false),
        (signed(102, json!({"name":"unsafe\u{202e}"})), true),
        (
            signed(103, json!({"name":"Bob", "display_name":"a".repeat(64)})),
            true,
        ),
        (
            signed(104, json!({"display_name":" \u{200b}\u{200d} "})),
            true,
        ),
        (signed(105, json!({"name":"A", "other":"nsec1test"})), true),
        (signed(105, json!({"name":"same timestamp"})), true),
        (
            signed(Timestamp::now().as_secs() + 3600, json!({"name":"future"})),
            true,
        ),
    ] {
        let request = book.preview_search(&key.npub()).unwrap();
        let (reply, ()) = tokio::join!(
            request.run(None),
            RequestSocket::pair(&listener, roster.event(), true, Some((&profile, complete)))
        );
        let report = reply.unwrap().apply(&mut book).unwrap();
        assert!(report.profile_warning.is_some());
        let Outcome::Search(Ok(review)) = report.outcome else {
            panic!("optional profile blocked roster")
        };
        assert_eq!(review.decision().unwrap().preview().public_name, None);
        let snapshot = book.current().unwrap();
        assert_eq!(
            snapshot.profiles.cached(key).unwrap().metadata().id(),
            initial.id
        );
        assert!(
            snapshot.discovery.evidence.history[&key]
                .iter()
                .all(|e| !e.json().contains("nsec1test"))
        );
    }
    drop(book);
    let book = open(&directory);
    assert_eq!(book.owner(roster.primary()).unwrap(), Some(grant));
    assert_eq!(
        book.contact(grant.contact)
            .unwrap()
            .unwrap()
            .alias
            .as_ref()
            .unwrap()
            .as_str(),
        "Private"
    );
    assert_eq!(
        book.current()
            .unwrap()
            .profiles
            .cached(key)
            .unwrap()
            .metadata()
            .id(),
        initial.id
    );
}

#[tokio::test]
async fn secret_bearing_conflict_preserves_safe_proof_and_prevents_reverification_until_successor()
{
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let a = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let b = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&a, &b]);
    let keys = Keys::generate();
    let roster =
        VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), Timestamp::now()).unwrap();
    let key = roster.account();
    let name = "amy@example.test";
    let profile = |at, label| {
        EventBuilder::new(
            Kind::Metadata,
            json!({"name":label,"nip05":name}).to_string(),
        )
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(&keys)
        .unwrap()
    };
    let valid = profile(100, "Amy");
    let unsafe_event = profile(100, "nsec1test");
    let newer = profile(101, "Amy");
    for (first, second, accepted) in [
        (&valid, &unsafe_event, false),
        (&valid, &valid, false),
        (&newer, &newer, true),
    ] {
        let request = book.preview_search(name).unwrap();
        let (reply, (), ()) = tokio::join!(
            request.resolve_fixture(key),
            RequestSocket::pair(&a, roster.event(), true, Some((first, true))),
            RequestSocket::pair(&b, roster.event(), true, Some((second, true)))
        );
        let report = reply.unwrap().apply(&mut book).unwrap();
        assert_eq!(matches!(report.outcome, Outcome::Search(Ok(_))), accepted);
        let history = &book.current().unwrap().discovery.evidence.history[&key];
        assert!(history.iter().any(|e| e.event().id == first.id));
        assert!(history.iter().all(|e| e.event().id != unsafe_event.id));
    }
}
