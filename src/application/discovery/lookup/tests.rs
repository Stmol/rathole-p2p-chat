use super::*;
use crate::{
    domain::{
        nostr::{NostrPolicy, NostrRow},
        relay::RelaySource,
    },
    invitation::{KIND, test_roster},
    network::identity::peer_id_from_secret,
    storage::{ProfileLock, StorageProfile},
};
use futures_util::{SinkExt, StreamExt};
use nostr::{
    event::{Event, EventBuilder, FinalizeEvent, Kind},
    key::Keys,
};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

fn open(directory: &tempfile::TempDir) -> ContactBook {
    let lock = ProfileLock::acquire(directory.path()).unwrap();
    let (_, mut db) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    ContactBook::new(StorageProfile::DevFile, lock.into(), db.load().unwrap())
}
fn configure(book: &mut ContactBook, listeners: &[&TcpListener]) {
    let rows = listeners
        .iter()
        .map(|listener| {
            NostrRow::new(
                &format!("ws://{}", listener.local_addr().unwrap()),
                RelaySource::User,
                true,
                false,
            )
            .unwrap()
        })
        .collect();
    book.save_nostr_policy(NostrPolicy::new(1, rows).unwrap())
        .unwrap();
}

struct RequestSocket(WebSocketStream<TcpStream>, Value);
impl RequestSocket {
    async fn pair(
        listener: &TcpListener,
        roster: &Event,
        complete: bool,
        profile: Option<(&Event, bool)>,
    ) {
        let (one, two) = tokio::join!(Self::accept(listener), Self::accept(listener));
        let (devices, metadata) = if one.1[2]["kinds"][0] == json!(KIND) {
            (one, two)
        } else {
            (two, one)
        };
        devices.answer(roster, complete).await;
        if let Some((profile, complete)) = profile {
            metadata.answer(profile, complete).await;
        } else {
            metadata.empty(Kind::Metadata).await;
        }
    }

    async fn empty(mut self, kind: Kind) {
        assert_eq!(self.1[2]["kinds"][0], json!(kind));
        self.0
            .send(Message::text(json!(["EOSE", self.1[1]]).to_string()))
            .await
            .unwrap();
    }

    async fn accept(listener: &TcpListener) -> Self {
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let request: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        Self(ws, request)
    }
    async fn answer(mut self, event: &Event, complete: bool) {
        assert_eq!(self.1[2]["kinds"][0], json!(event.kind));
        assert_eq!(self.1[2]["authors"][0], event.pubkey.to_hex());
        let id = &self.1[1];
        self.0
            .send(Message::text(json!(["EVENT", id, event]).to_string()))
            .await
            .unwrap();
        if complete {
            self.0
                .send(Message::text(json!(["EOSE", id]).to_string()))
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn incomplete_withdrawal_survives_restart_and_invalidates_replay() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let a = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let b = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&a, &b]);
    let owner = Keys::generate();
    let account = AccountId::from_public_key(owner.public_key()).unwrap();
    let primary = iroh::SecretKey::generate();
    let secondary = iroh::SecretKey::generate();
    let now = Timestamp::now();
    let initial = test_roster(&owner, &[&primary, &secondary], &[], now.as_secs() - 1)
        .into_verified(now)
        .unwrap();
    let withdrawn = test_roster(
        &owner,
        &[&primary],
        &[peer_id_from_secret(&secondary)],
        now.as_secs(),
    )
    .into_verified(now)
    .unwrap();
    let search = book.preview_search(&account.npub()).unwrap();
    let pair = async {
        tokio::join!(
            RequestSocket::pair(&a, initial.event(), true, None),
            RequestSocket::pair(&b, withdrawn.event(), false, None)
        );
    };
    let (result, ()) =
        tokio::time::timeout(DEADLINE, async { tokio::join!(search.run(None), pair) })
            .await
            .unwrap();
    let report = result.unwrap().apply(&mut book).unwrap();
    assert!(matches!(report.outcome, Outcome::Search(Err(_))));
    assert_eq!(report.sources.len(), 4);
    drop(book);
    let mut book = open(&directory);
    configure(&mut book, &[&a]);
    // Both explicit add and offline import pass through this admission path.
    let replay = initial.clone().confirm(account, now).unwrap();
    assert!(
        book.offline(|db, _| db.accept(replay, |_, _| panic!("replay offered for approval")))
            .is_err()
    );
    for (event, accepted) in [(&initial, false), (&withdrawn, true)] {
        let search = book.preview_search(&account.npub()).unwrap();
        let (result, ()) = tokio::join!(
            search.run(None),
            RequestSocket::pair(&a, event.event(), true, None)
        );
        let report = result.unwrap().apply(&mut book).unwrap();
        assert_eq!(matches!(report.outcome, Outcome::Search(Ok(_))), accepted);
        assert_eq!(book.current().unwrap().grants().count(), 0);
    }
    drop(book);
    let db = rusqlite::Connection::open(directory.path().join("rathole.db")).unwrap();
    assert_eq!(
        db.execute("UPDATE discovery_evidence SET event='{}'", [])
            .unwrap(),
        1
    );
    let lock = ProfileLock::acquire(directory.path()).unwrap();
    assert!(account::reopen(&lock).is_err());
}

#[tokio::test]
async fn requests_are_cancellable_and_unapproved_hints_and_secrets_never_leave_the_preview() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    for secret in [
        "nsec1secret@example.test",
        "NSEC1secret@example.test",
        "ncryptsec1secret@example.test",
        "NCRYPTSEC1secret@example.test",
        "amy-nsec1secret@example.test",
    ] {
        let error = book.preview_search(secret).err().unwrap().to_string();
        assert!(!error.contains("secret"));
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&listener]);
    let key = AccountId::from_public_key(Keys::generate().public_key()).unwrap();
    let encoded =
        PublicProfile::selected(key, &[RelayHint::parse("wss://unapproved.test").unwrap()])
            .unwrap()
            .encode()
            .unwrap();
    let search = book.preview_search(&encoded).unwrap();
    assert_eq!(search.destinations().len(), 1);
    assert_eq!(search.pinned_account(), Some(key));
    assert_eq!(search.hints().len(), 1);
    let client = tokio::spawn(search.run(None));
    let (mut socket, mut second) = tokio::join!(
        RequestSocket::accept(&listener),
        RequestSocket::accept(&listener)
    );
    book.cancel_lookup();
    assert!(client.await.unwrap().is_err());
    assert!(!matches!(socket.0.next().await, Some(Ok(_))));
    assert!(!matches!(second.0.next().await, Some(Ok(_))));
    let search = book.preview_search(&key.npub()).unwrap();
    let client = tokio::spawn(search.run(None));
    let _socket = RequestSocket::accept(&listener).await;
    tokio::time::pause();
    tokio::time::advance(DEADLINE).await;
    let report = client.await.unwrap().unwrap().apply(&mut book).unwrap();
    assert!(matches!(
        report.sources[0].status,
        discovery::SourceStatus::Unavailable(_)
    ));
}

#[tokio::test]
async fn address_refresh_never_follows_a_reassigned_key_or_changes_grants() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&listener]);
    let keys = Keys::generate();
    let now = Timestamp::now();
    let roster = VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), now).unwrap();
    let key = roster.account();
    book.offline(|db, _| db.accept(roster.clone().confirm(key, now)?, |_, _| Ok(())))
        .unwrap();
    let grant = book.owner(roster.primary()).unwrap().unwrap();
    let name = "amy@example.test";
    let profile = EventBuilder::new(Kind::Metadata, json!({"nip05":name}).to_string())
        .finalize(&keys)
        .unwrap();
    let serve = || RequestSocket::pair(&listener, roster.event(), true, Some((&profile, true)));
    for stale in [true, false] {
        let search = book.preview_search(name).unwrap();
        let (result, ()) = tokio::join!(
            search.resolve(Some(key), |n| async move { n.resolve_fixture(key).await }),
            serve()
        );
        let Outcome::Search(Ok(review)) = result.unwrap().apply(&mut book).unwrap().outcome else {
            panic!("missing review")
        };
        if stale {
            book.cancel_lookup();
        }
        assert_eq!(review.bind(&mut book, grant.contact, key).is_ok(), !stale);
    }
    let refresh = book.preview_refresh(grant.contact).unwrap();
    tokio::time::pause();
    let result = refresh
        .timeout_fixture()
        .await
        .unwrap()
        .apply(&mut book)
        .unwrap();
    tokio::time::resume();
    assert!(matches!(result.outcome, Outcome::Unavailable(..)));
    assert_eq!(book.bound_name(grant.contact).unwrap(), Some(name));
    let refresh = book.preview_refresh(grant.contact).unwrap();
    let (result, ()) = tokio::join!(refresh.resolve_fixture(key), serve());
    assert!(matches!(
        result.unwrap().apply(&mut book).unwrap().outcome,
        Outcome::Verified(_)
    ));
    let other = AccountId::from_public_key(Keys::generate().public_key()).unwrap();
    let refresh = book.preview_refresh(grant.contact).unwrap();
    let result = tokio::select! {
        _=listener.accept()=>panic!("query for reassigned key"),
        result=refresh.resolve_fixture(other)=>result.unwrap(),
    };
    assert!(matches!(
        result.apply(&mut book).unwrap().outcome,
        Outcome::Reassigned(_)
    ));
    drop(book);
    let book = open(&directory);
    assert_eq!(book.bound_name(grant.contact).unwrap(), None);
    assert_eq!(book.owner(roster.primary()).unwrap(), Some(grant));
}

#[tokio::test]
async fn removal_cancels_pending_refresh_and_blocks_a_resigned_replay() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&listener]);
    let keys = Keys::generate();
    let now = Timestamp::now();
    let roster = VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), now).unwrap();
    let key = roster.account();
    book.offline(|db, _| db.accept(roster.clone().confirm(key, now)?, |_, _| Ok(())))
        .unwrap();
    let id = book.owner(roster.primary()).unwrap().unwrap().contact;
    let name = Identifier::parse("amy@example.test").unwrap();
    let profile = EventBuilder::new(Kind::Metadata, json!({"nip05":name.as_str()}).to_string())
        .finalize(&keys)
        .unwrap();
    let proof =
        discovery::evidence::Evidence::parse(key, &serde_json::to_string(&profile).unwrap())
            .unwrap();
    let binding = Binding {
        account: key,
        name,
        proof,
    };
    book.offline(|db, snapshot| db.set_binding(snapshot, id, Some(&binding)))
        .unwrap();
    let refresh = book.preview_refresh(id).unwrap();
    book.remove_contact(id).unwrap();
    assert!(book.bound_name(id).unwrap().is_none());
    let cancelled = refresh
        .resolve(None, |_| async { panic!("obsolete refresh reached HTTPS") })
        .await;
    assert!(cancelled.is_err());
    let mut resigned = roster.event().clone();
    resigned.sig = keys.sign_schnorr(resigned.id.as_bytes());
    assert_ne!(resigned.sig, roster.event().sig);
    resigned.verify().unwrap();
    let search = book.preview_search(&key.npub()).unwrap();
    let (result, ()) = tokio::join!(
        search.run(None),
        RequestSocket::pair(&listener, &resigned, true, None)
    );
    let Outcome::Search(Err(error)) = result.unwrap().apply(&mut book).unwrap().outcome else {
        panic!("resigned replay offered for review")
    };
    assert!(error.to_string().contains("local removal"));
}

#[tokio::test]
async fn capacity_check_counts_names_and_final_hint_selection_before_io() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&listener]);
    let mut search = book.preview_search("amy@example.test").unwrap();
    search.remaining = 2 * discovery::MAX_MESSAGES - 1;
    let result = search
        .resolve(None, |_| async {
            panic!("insufficient evidence capacity reached HTTPS")
        })
        .await;
    assert!(result.err().unwrap().to_string().contains("evidence rows"));
    let key = AccountId::from_public_key(Keys::generate().public_key()).unwrap();
    let encoded =
        PublicProfile::selected(key, &[RelayHint::parse("wss://additional.test").unwrap()])
            .unwrap()
            .encode()
            .unwrap();
    let mut search = book.preview_search(&encoded).unwrap();
    search.remaining = discovery::MAX_MESSAGES;
    search.approve_hint(0).unwrap();
    tokio::select! {
        _=listener.accept()=>panic!("insufficient evidence capacity reached relay"),
        result=search.run(None)=>assert!(result.err().unwrap().to_string().contains("evidence rows")),
    }
    let mut search = book.preview_search(&encoded).unwrap();
    search.remaining = discovery::MAX_MESSAGES;
    let (result, ()) = tokio::join!(search.run(None), async {
        RequestSocket::accept(&listener).await.empty(KIND).await;
    });
    let report = result.unwrap().apply(&mut book).unwrap();
    assert_eq!(report.sources.len(), 1);
    assert!(report.profile_warning.unwrap().contains("skipped"));
}

#[tokio::test]
async fn chosen_profile_has_separate_routes_and_rejects_older_key_results() {
    let directory = tempfile::tempdir().unwrap();
    let mut book = open(&directory);
    let ordinary = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let index = TcpListener::bind("127.0.0.1:0").await.unwrap();
    configure(&mut book, &[&ordinary]);
    let keys = Keys::generate();
    let roster =
        VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), Timestamp::now()).unwrap();
    let account = roster.account();
    let signed = |at| {
        EventBuilder::new(Kind::Metadata, json!({"name":"Bob"}).to_string())
            .custom_created_at(Timestamp::from_secs(at))
            .finalize(&keys)
            .unwrap()
    };
    let indexed = signed(100);
    let selected = || {
        Target::Candidate(super::names::Selected {
            account,
            id: indexed.id,
            created_at: indexed.created_at,
            index: Some(RelayHint::parse("wss://index.example.org").unwrap()),
        })
    };
    let mut search = book.preview(selected()).unwrap();
    search.approve_hint(0).unwrap();
    assert_eq!(search.destinations().len(), 1);
    assert_eq!(search.relays.relays().len(), 2);
    search.remaining = discovery::MAX_MESSAGES * 3 - 1;
    assert!(
        search
            .run(None)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("evidence rows")
    );
    let extra = Relay::saved(&format!("ws://{}", index.local_addr().unwrap())).unwrap();
    for current in [signed(99), indexed.clone()] {
        let mut search = book.preview(selected()).unwrap();
        // Isolated fixture for the approved profile-only route. Public
        // hints in production must resolve exclusively to public addresses.
        let routes = vec![search.destinations()[0].clone(), extra.clone()];
        search.relays = SearchRelays::selected(&routes, routes.clone()).unwrap();
        let (completion, (), ()) = tokio::time::timeout(DEADLINE, async {
            tokio::join!(
                search.run(None),
                RequestSocket::pair(&ordinary, roster.event(), true, None),
                async {
                    RequestSocket::accept(&index)
                        .await
                        .answer(&current, true)
                        .await
                }
            )
        })
        .await
        .unwrap();
        let report = completion.unwrap().apply(&mut book).unwrap();
        assert_eq!(report.sources.len(), 3);
        assert_eq!(report.profile_warning.is_some(), current.id != indexed.id);
        let Outcome::Search(Ok(review)) = report.outcome else {
            panic!("expected roster")
        };
        assert_eq!(review.profile.is_some(), current.id == indexed.id);
        assert!(review.pinned.is_none());
    }
}

mod approval;
mod names;
