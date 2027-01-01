use super::*;
use crate::{
    invitation::{IDENTIFIER, KIND},
    network::identity::{peer_id_from_secret, restore_secret},
    storage::{ProfileLock, StorageProfile, account},
};
use futures_util::{SinkExt, StreamExt};
use nostr::event::{Event, EventBuilder, FinalizeEvent, Kind};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message};

async fn mapping(account: AccountId) -> Mapping {
    let name = Identifier::parse("amy@example.test").unwrap();
    let account = name.resolve_fixture(account).await.unwrap();
    Mapping { name, account }
}

pub(in crate::application) struct LocalRelay {
    pub(in crate::application) listener: TcpListener,
    account: AccountId,
}

impl LocalRelay {
    pub(in crate::application) async fn start(account: AccountId) -> (Self, Relay) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay = Relay::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
        (Self { listener, account }, relay)
    }

    pub(in crate::application) async fn request(
        &self,
    ) -> (
        tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
        Value,
    ) {
        let (connection, _) = self.listener.accept().await.unwrap();
        let mut ws = accept_async(connection).await.unwrap();
        let message = ws.next().await.unwrap().unwrap();
        (
            ws,
            serde_json::from_str(message.to_text().unwrap()).unwrap(),
        )
    }

    pub(in crate::application) async fn read(&self, kind: Kind, event: Option<&Event>) {
        let (ws, message) = self.request().await;
        self.respond(ws, message, kind, event).await;
    }

    pub(in crate::application) async fn friend(
        &self,
        roster: Option<&Event>,
        profile: Option<&Event>,
    ) {
        let (first, second) = tokio::join!(self.request(), self.request());
        let (devices, metadata) = if first.1[2]["kinds"] == json!([KIND]) {
            (first, second)
        } else {
            (second, first)
        };
        self.respond(devices.0, devices.1, KIND, roster).await;
        self.respond(metadata.0, metadata.1, Kind::Metadata, profile)
            .await;
    }

    async fn respond(
        &self,
        mut ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
        message: Value,
        kind: Kind,
        event: Option<&Event>,
    ) {
        assert_eq!(message[0], "REQ");
        assert_eq!(message[2]["authors"], json!([self.account.hex()]));
        assert_eq!(message[2]["kinds"], json!([kind]));
        if kind == KIND {
            assert_eq!(message[2]["#d"], json!([IDENTIFIER]));
        }
        let id = &message[1];
        if let Some(event) = event {
            ws.send(Message::text(json!(["EVENT", id, event]).to_string()))
                .await
                .unwrap();
        }
        ws.send(Message::text(json!(["EOSE", id]).to_string()))
            .await
            .unwrap();
    }

    pub(in crate::application) async fn write(&self, kind: Kind, accept: bool) -> Event {
        let (mut ws, message) = self.request().await;
        assert_eq!(message[0], "EVENT");
        let event: Event = serde_json::from_value(message[1].clone()).unwrap();
        event.verify().unwrap();
        assert_eq!(event.kind, kind);
        assert_eq!(event.pubkey.to_hex(), self.account.hex());
        ws.send(Message::text(
            json!(["OK", event.id, accept, ""]).to_string(),
        ))
        .await
        .unwrap();
        event
    }
}

#[tokio::test]
async fn domain_publication_lookup_and_explicit_grant_survive_restart() {
    let owner = tempfile::tempdir().unwrap();
    let friend = tempfile::tempdir().unwrap();
    let owner_lock = ProfileLock::acquire(owner.path()).unwrap();
    let bootstrap = |lock| account::bootstrap(StorageProfile::DevFile, lock).unwrap();
    let (identity, _) = bootstrap(&owner_lock);
    let account = identity.account_id;
    let (server, relay) = LocalRelay::start(account).await;
    let requests = async {
        server.read(Kind::Metadata, None).await;
        let profile = server.write(Kind::Metadata, true).await;
        assert_eq!(
            profile.content,
            json!({"nip05":"amy@example.test"}).to_string()
        );
        server.write(KIND, true).await;
        // A second publication must leave matching metadata intact.
        server.read(Kind::Metadata, Some(&profile)).await;
        let roster = server.write(KIND, true).await;
        server.read(Kind::Metadata, Some(&profile)).await;
        server.read(KIND, Some(&roster)).await;
        server.read(KIND, Some(&roster)).await;
    };
    let client = async {
        for attempt in 0..2 {
            let (identity, repository) = bootstrap(&owner_lock);
            let receipt = publish(&relay, repository, identity, Some(mapping(account).await))
                .await
                .unwrap();
            if attempt == 0 {
                let error = receipt.report(&mut [][..]).unwrap_err().to_string();
                assert!(error.contains("Relay acknowledged name profile"));
                assert!(error.contains("Relay acknowledged roster"));
            } else {
                let mut output = Vec::new();
                receipt.report(&mut output).unwrap();
                assert!(output.starts_with(b"Relay acknowledged roster"));
            }
        }
        let verified = Target::Name(mapping(account).await)
            .lookup(&relay, Some(account))
            .await
            .unwrap();
        assert_eq!(
            verified.roster.json(),
            Target::resolve(&account.npub())
                .await
                .unwrap()
                .lookup(&relay, None)
                .await
                .unwrap()
                .roster
                .json()
        );
        assert!(!friend.path().join("rathole.db").exists());
        let lock = ProfileLock::acquire(friend.path()).unwrap();
        let repository = || {
            account::bootstrap(StorageProfile::DevFile, &lock)
                .unwrap()
                .1
        };
        let approved = verified.roster.confirm(account, Timestamp::now()).unwrap();
        repository().accept(approved, |_, _| Ok(())).unwrap();
        let stored = repository().load().unwrap();
        let mut grants = stored.grants();
        let (peer, grant) = grants.next().unwrap();
        assert_eq!(grants.next(), None);
        assert_eq!(
            stored.contact(grant.contact).unwrap().kind,
            crate::domain::contact::ContactKind::Verified(account)
        );
        assert_eq!(
            peer,
            &peer_id_from_secret(&restore_secret(identity.device.as_ref()).unwrap())
        );
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(requests, client);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn mismatched_key_prevents_any_relay_connection() {
    let account = AccountId::from_public_key(nostr::key::Keys::generate().public_key()).unwrap();
    let other = AccountId::from_public_key(nostr::key::Keys::generate().public_key()).unwrap();
    let (server, relay) = LocalRelay::start(account).await;
    for target in [
        Target::resolve(&other.npub()).await.unwrap(),
        Target::Name(mapping(other).await),
    ] {
        tokio::select! {
            connection = server.listener.accept() => panic!("unexpected relay connection: {connection:?}"),
            result = target.lookup(&relay, Some(account)) => assert!(result.unwrap_err().to_string().contains("expected npub")),
        }
    }
}

#[tokio::test]
async fn relay_replay_cannot_reverse_an_imported_withdrawal() {
    let owner = nostr::key::Keys::generate();
    let account = AccountId::from_public_key(owner.public_key()).unwrap();
    let friend = tempfile::tempdir().unwrap();
    let lock = ProfileLock::acquire(friend.path()).unwrap();
    let (local, mut repository) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    let primary = iroh::SecretKey::generate();
    let secondary = iroh::SecretKey::generate();
    let now = Timestamp::now();
    let initial =
        crate::invitation::test_roster(&owner, &[&primary, &secondary], &[], now.as_secs() - 1)
            .into_verified(now)
            .unwrap();
    let withdrawn = crate::invitation::test_roster(
        &owner,
        &[&primary],
        &[peer_id_from_secret(&secondary)],
        now.as_secs(),
    )
    .into_verified(now)
    .unwrap();
    let (server, relay) = LocalRelay::start(account).await;
    for (event, success, count) in [
        (&initial, true, 2),
        (&withdrawn, true, 1),
        (&initial, false, 1),
    ] {
        let (_, found) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(
                server.read(KIND, Some(event.event())),
                relay.roster(account)
            )
        })
        .await
        .unwrap();
        let evidence = found.unwrap();
        assert!(
            evidence
                .clone()
                .confirm(local.account_id, Timestamp::now())
                .is_err()
        );
        let confirmed = evidence.confirm(account, Timestamp::now()).unwrap();
        assert_eq!(repository.accept(confirmed, |_, _| Ok(())).is_ok(), success);
        assert_eq!(repository.load().unwrap().grants().count(), count);
    }
}

#[tokio::test]
async fn named_publication_distinguishes_mapping_mismatch_and_partial_failure() {
    let owner = tempfile::tempdir().unwrap();
    let lock = ProfileLock::acquire(owner.path()).unwrap();
    let (identity, repository) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    let account = identity.account_id;
    let (server, relay) = LocalRelay::start(account).await;
    let other = AccountId::from_public_key(nostr::key::Keys::generate().public_key()).unwrap();
    let error = publish(&relay, repository, identity, Some(mapping(other).await))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("domain mapping"));
    let (identity, repository) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    assert!(identity.authority.roster().is_none());
    let requests = async {
        server.read(Kind::Metadata, None).await;
        server.write(Kind::Metadata, true).await;
        server.write(KIND, false).await;
    };
    let name = mapping(account).await;
    let publication = std::pin::pin!(publish(&relay, repository, identity, Some(name)));
    let (_, result) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(requests, publication)
    })
    .await
    .unwrap();
    let error = result.unwrap_err().to_string();
    assert!(error.contains("Relay acknowledged name profile"));
    assert!(error.contains("roster publication unconfirmed"));
    let (identity, _) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    assert!(identity.authority.roster().is_some());
}

#[tokio::test]
async fn named_cli_approval_cannot_ignore_a_newer_signed_profile() {
    use crate::application::contacts::ContactBook;
    let directory = tempfile::tempdir().unwrap();
    let lock = ProfileLock::acquire(directory.path()).unwrap();
    let mut book = ContactBook::open_locked(StorageProfile::DevFile, lock).unwrap();
    let keys = nostr::key::Keys::generate();
    let now = Timestamp::now();
    let roster = VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), now).unwrap();
    let key = roster.account();
    let (server, relay) = LocalRelay::start(key).await;
    let profile = |name: &str, at| {
        EventBuilder::new(Kind::Metadata, json!({"nip05":name}).to_string())
            .custom_created_at(at)
            .finalize(&keys)
            .unwrap()
    };
    let latest = profile("other@example.test", now);
    let known = Evidence::parse(key, &serde_json::to_string(&latest).unwrap()).unwrap();
    book.offline(|db, snapshot| db.remember(snapshot, key, &[known]))
        .unwrap();
    let target = Target::Name(mapping(key).await);
    let older = profile("amy@example.test", Timestamp::from_secs(now.as_secs() - 1));
    let (found, ()) = tokio::join!(target.lookup(&relay, Some(key)), async {
        server.read(Kind::Metadata, Some(&older)).await;
        server.read(KIND, Some(roster.event())).await;
    });
    let found = found.unwrap();
    let error = invitations::approve(
        &mut book,
        found.roster.confirm(key, now).unwrap(),
        found.profile,
    )
    .unwrap_err();
    assert!(error.to_string().contains("signed profile conflicts"));
    assert_eq!(book.current().unwrap().grants().count(), 0);
}
