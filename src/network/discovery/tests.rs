use super::*;
use nostr::{
    event::{EventBuilder, FinalizeEvent, Tag},
    key::Keys,
};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_tungstenite::{accept_hdr_async, tungstenite::handshake::server::Request};

mod index;

async fn server(messages: Vec<String>) -> (Relay, JoinHandle<Value>) {
    const ROUTE: &str = "/@alice?name=a@b";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = Relay::parse(&format!("ws://{}{ROUTE}", listener.local_addr().unwrap())).unwrap();
    let task = tokio::spawn(async move {
        let (connection, _) = listener.accept().await.unwrap();
        let mut ws = accept_hdr_async(connection, |request: &Request, response| {
            assert_eq!(request.uri().path_and_query().unwrap().as_str(), ROUTE);
            Ok(response)
        })
        .await
        .unwrap();
        let request = ws.next().await.unwrap().unwrap();
        for message in messages {
            ws.send(Message::text(message)).await.unwrap();
        }
        serde_json::from_str(request.to_text().unwrap()).unwrap()
    });
    (relay, task)
}

fn eose() -> String {
    json!(["EOSE", SUBSCRIPTION]).to_string()
}

fn reply(event: &Event) -> String {
    json!(["EVENT", SUBSCRIPTION, event]).to_string()
}

#[test]
fn only_explicit_safe_relay_schemes_and_hosts() {
    for url in [
        "wss://relay.example/path",
        "wss://relay.example/@alice",
        "wss://relay.example?name=a@b",
        "ws://127.0.0.1/?name=a@b",
        "ws://127.0.0.1:8765",
        "ws://[::1]/@alice",
    ] {
        Relay::parse(url).unwrap();
    }
    for url in [
        "ws://localhost",
        "ws://127.1",
        "ws://2130706433",
        "ws://relay.example",
        "wss://user@relay.example",
        "wss://@relay.example",
        "wss://:@relay.example",
        "wss://:pass@relay.example",
        "wss://user:pass@relay.example/@alice",
        "wss://user@@relay.example?name=a@b",
        "ws://@127.0.0.1/@alice",
        "wss:///@relay.example",
        "wss:////relay.example/@alice",
        "wss://relay.example\\@alice",
        "wss://relay.example/ @alice",
        "wss://relay.example#url",
        "https://relay.example",
        "wss://relay.example/\n",
        "wss://relay.example:0",
    ] {
        assert!(Relay::parse(url).is_err(), "{url}");
    }
}

#[tokio::test]
async fn relay_requires_acknowledgement_of_the_exact_event() {
    let event = EventBuilder::new(Kind::Metadata, "{}")
        .finalize(&Keys::generate())
        .unwrap();
    for (response, accepted) in [
        (json!(["OK", event.id, true, ""]), true),
        (json!(["OK", event.id, false, "denied"]), false),
        (json!(["OK", "00".repeat(32), true, ""]), false),
        (json!(["OK", event.id, true, "", "extra"]), false),
        (json!(["EOSE", SUBSCRIPTION]), false),
    ] {
        let (relay, task) = server(vec![response.to_string()]).await;
        assert_eq!(relay.publish(&event).await.is_ok(), accepted);
        assert_eq!(task.await.unwrap(), json!(["EVENT", event]));
    }
}

#[tokio::test]
async fn deadline_includes_websocket_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = Relay::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
    let event = EventBuilder::new(Kind::Metadata, "{}")
        .finalize(&Keys::generate())
        .unwrap();
    let client = tokio::spawn(async move { relay.publish(&event).await });
    let _stream = listener.accept().await.unwrap();
    tokio::time::pause();
    tokio::time::advance(DEADLINE).await;
    assert!(
        client
            .await
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("deadline")
    );
}

#[tokio::test]
async fn signed_profiles_require_an_object_and_the_latest_exact_name() {
    let keys = Keys::generate();
    let account = AccountId::from_public_key(keys.public_key()).unwrap();
    let name = "amy@example.test";
    let now = Timestamp::now();
    let previous = EventBuilder::new(Kind::Metadata, json!({"nip05":name}).to_string())
        .custom_created_at(Timestamp::from_secs(now.as_secs() - 1))
        .finalize(&keys)
        .unwrap();
    for content in [
        json!([name]),
        json!({"nip05":"bob@example.test"}),
        json!({"name":"amy"}),
    ] {
        let current = EventBuilder::new(Kind::Metadata, content.to_string())
            .finalize(&keys)
            .unwrap();
        let (relay, task) = server(vec![reply(&previous), reply(&current), eose()]).await;
        assert!(relay.profile(account, name).await.is_err());
        task.await.unwrap();
    }
}

#[tokio::test]
async fn verifies_complete_roster_history_and_rejects_bad_snapshots() {
    let keys = Keys::generate();
    let account = AccountId::from_public_key(keys.public_key()).unwrap();
    let device = iroh::SecretKey::generate();
    let now = Timestamp::now();
    let issue =
        |seconds| VerifiedInvitation::issue(&keys, &device, Timestamp::from_secs(seconds)).unwrap();
    let previous = issue(now.as_secs() - 1);
    let current = issue(now.as_secs());
    let latest = reply(current.event());
    let (relay, server_task) = server(vec![
        latest.clone(),
        reply(previous.event()),
        latest.clone(),
        eose(),
    ])
    .await;
    assert_eq!(relay.roster(account).await.unwrap().json(), current.json());
    assert_eq!(
        server_task.await.unwrap(),
        json!(["REQ", SUBSCRIPTION, {"authors":[account.hex()], "kinds":[KIND], "#d":[IDENTIFIER]}])
    );

    let other = VerifiedInvitation::issue(&Keys::generate(), &device, now).unwrap();
    let conflict = VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), now).unwrap();
    let wrong_scope = EventBuilder::new(KIND, &current.event().content)
        .tag(Tag::identifier("wrong"))
        .finalize(&keys)
        .unwrap();
    let mut forged = current.event().clone();
    forged.content.push(' ');
    let duplicate = format!(
        r#"["EVENT","{SUBSCRIPTION}",{{"pubkey":"{}",{}]"#,
        account.hex(),
        &current.json()[1..]
    );
    for messages in [
        vec![],
        vec![eose()],
        vec![latest.clone()],
        vec![latest.clone(), json!(["EOSE", "another"]).to_string()],
        vec![latest.clone(), reply(conflict.event()), eose()],
        vec![reply(other.event()), eose()],
        vec![reply(&wrong_scope), eose()],
        vec![reply(&forged), eose()],
        vec![duplicate, eose()],
        vec![reply(issue(1).event()), eose()],
        vec![
            latest.clone(),
            reply(issue(now.as_secs() + 3600).event()),
            eose(),
        ],
        vec![latest; MAX_MESSAGES],
        vec!["x".repeat(MAX_BYTES + 1)],
    ] {
        let (relay, task) = server(messages).await;
        assert!(relay.roster(account).await.is_err());
        task.await.unwrap();
    }
}

#[tokio::test]
async fn approved_wss_uses_pinned_socket_and_original_hostname() {
    let hint = RelayHint::parse("wss://relay.test").unwrap();
    for host in ["relay.test", "wrong.test"] {
        let (tls, listener, destination) = crate::network::nip05::tests::tls_fixture(host)
            .await
            .unwrap();
        let server = async {
            let (socket, _) = listener.accept().await.unwrap();
            let handshake = tls.accept(socket).await;
            if host == "wrong.test" {
                assert!(handshake.is_err());
                return;
            }
            let stream = handshake.unwrap();
            assert_eq!(stream.get_ref().1.server_name(), Some("relay.test"));
            accept_hdr_async(stream, |req: &Request, response| {
                assert_eq!(req.headers()["host"], "relay.test");
                Ok(response)
            })
            .await
            .unwrap();
        };
        let (client, ()) = tokio::join!(handshake(hint.relay(), destination), server);
        assert_eq!(client.is_ok(), host == "relay.test");
    }
}

async fn query_pair(
    account: AccountId,
    first: Vec<String>,
    second: Vec<String>,
    kind: Kind,
) -> Observations {
    let (a, server_a) = server(first).await;
    let (b, server_b) = server(second).await;
    let deadline = Instant::now() + DEADLINE;
    let (a, b) = tokio::join!(
        subscribe(&a, Filter::Author(account, kind), deadline),
        subscribe(&b, Filter::Author(account, kind), deadline)
    );
    server_a.await.unwrap();
    server_b.await.unwrap();
    Observations {
        account,
        subscriptions: vec![a, b],
    }
}

#[tokio::test]
async fn stronger_signed_evidence_survives_bad_tails_and_requires_a_complete_successor() {
    use crate::{invitation::test_roster, network::identity::peer_id_from_secret};
    let keys = Keys::generate();
    let account = AccountId::from_public_key(keys.public_key()).unwrap();
    let primary = iroh::SecretKey::generate();
    let secondary = iroh::SecretKey::generate();
    let now = Timestamp::from_secs(500);
    let initial = test_roster(&keys, &[&primary, &secondary], &[], 100)
        .into_verified(now)
        .unwrap();
    let withdrawal = |revision| {
        test_roster(
            &keys,
            &[&primary],
            &[peer_id_from_secret(&secondary)],
            revision,
        )
        .into_verified(Timestamp::from_secs(revision))
        .unwrap()
    };
    let r2 = withdrawal(200);
    let r3 = withdrawal(300);
    let first = vec![reply(initial.event()), eose()];
    for tail in [
        vec![],
        vec!["bad".into()],
        vec![json!(["EOSE", "wrong"]).to_string()],
    ] {
        for reverse in [false, true] {
            let mut second = vec![reply(r2.event())];
            second.extend(tail.clone());
            let mut observations = query_pair(account, first.clone(), second, KIND).await;
            if reverse {
                observations.subscriptions.reverse();
            }
            let result = observations.select(None, &[], now).unwrap();
            assert!(result.roster.is_err());
            assert!(result.sources.iter().any(|s| matches!(
                s.status,
                SourceStatus::Incomplete(_) | SourceStatus::Invalid(_)
            )));
            for (event, accepted) in [(&initial, false), (&r2, true), (&r3, true)] {
                let next = query_pair(
                    account,
                    vec![reply(event.event()), eose()],
                    vec![reply(r2.event())],
                    KIND,
                )
                .await;
                assert_eq!(
                    next.select(None, &result.barriers, now)
                        .unwrap()
                        .roster
                        .is_ok(),
                    accepted
                );
            }
        }
    }
    let sign = |body: String| {
        EventBuilder::new(KIND, body)
            .tag(Tag::identifier(IDENTIFIER))
            .custom_created_at(Timestamp::from_secs(200))
            .finalize(&keys)
            .unwrap()
    };
    let content: Value = serde_json::from_str(&r2.event().content).unwrap();
    let invalid_consent = r2.event().content.replace(
        content["devices"][0]["consent"].as_str().unwrap(),
        &"00".repeat(64),
    );
    let invalid_consent = sign(invalid_consent);
    assert!(
        VerifiedInvitation::parse(&serde_json::to_string(&invalid_consent).unwrap())
            .unwrap_err()
            .to_string()
            .contains("consent")
    );
    let mut forged = r2.event().clone();
    forged.content.push(' ');
    let other = VerifiedInvitation::issue(&Keys::generate(), &primary, now).unwrap();
    for (event, accepted) in [
        (forged, true),
        (other.event().clone(), true),
        (sign("{}".into()), false),
        (invalid_consent, false),
        (withdrawal(501).event().clone(), false),
    ] {
        let result = query_pair(account, first.clone(), vec![reply(&event)], KIND)
            .await
            .select(None, &[], now)
            .unwrap();
        assert_eq!(result.roster.is_ok(), accepted);
        if accepted {
            if event.pubkey == keys.public_key() {
                assert_eq!(result.sources[1].status, SourceStatus::InvalidSignature);
            } else {
                assert!(matches!(result.sources[1].status, SourceStatus::Invalid(_)));
            }
        }
    }
    let reset = VerifiedInvitation::issue(&keys, &primary, Timestamp::from_secs(300)).unwrap();
    let result = query_pair(
        account,
        vec![reply(reset.event()), eose()],
        vec![eose()],
        KIND,
    )
    .await
    .select(Some(&r2), &[], now)
    .unwrap();
    assert!(result.roster.is_err());
    let conflict = query_pair(
        account,
        vec![reply(reset.event()), eose()],
        vec![reply(r3.event())],
        KIND,
    )
    .await
    .select(None, &[], now)
    .unwrap();
    assert!(conflict.roster.is_err());
    assert_eq!(conflict.barriers.len(), 2);
}

#[tokio::test]
async fn a_name_requires_unique_latest_signed_metadata_and_its_own_complete_source() {
    let keys = Keys::generate();
    let account = AccountId::from_public_key(keys.public_key()).unwrap();
    let name = crate::network::nip05::Identifier::parse("amy@example.test").unwrap();
    let profile = |revision, identifier: &str| {
        EventBuilder::new(Kind::Metadata, json!({"nip05":identifier}).to_string())
            .custom_created_at(Timestamp::from_secs(revision))
            .finalize(&keys)
            .unwrap()
    };
    let current = profile(100, name.as_str());
    for (other, complete, accepted) in [
        (current.clone(), false, true),
        (profile(100, "other"), true, false),
        (profile(101, "other"), true, false),
        (profile(101, name.as_str()), false, false),
        (profile(101, name.as_str()), true, true),
    ] {
        let mut second = vec![reply(&other)];
        if complete {
            second.push(eose())
        }
        let observations = query_pair(
            account,
            vec![reply(&current), eose()],
            second,
            Kind::Metadata,
        )
        .await;
        let result = observations
            .select(None, &[], Timestamp::from_secs(101))
            .unwrap();
        assert_eq!(
            matches!(result.profile, Ok(Some(proof)) if proof.check_binding(&name).is_ok()),
            accepted
        );
    }
}

#[tokio::test]
async fn deadline_drops_socket_but_keeps_authenticated_events() {
    let keys = Keys::generate();
    let now = Timestamp::now();
    let roster = VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), now).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = Relay::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
    let key = roster.account();
    let client = tokio::spawn(async move {
        subscribe(&relay, Filter::Author(key, KIND), Instant::now() + DEADLINE).await
    });
    let mut server = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0)
        .await
        .unwrap();
    server.next().await.unwrap().unwrap();
    server
        .send(Message::text(reply(roster.event())))
        .await
        .unwrap();
    // A pong proves the subscription already consumed the preceding event.
    server
        .send(Message::Ping(Default::default()))
        .await
        .unwrap();
    assert!(matches!(server.next().await, Some(Ok(Message::Pong(_)))));
    tokio::time::pause();
    tokio::time::advance(DEADLINE).await;
    let subscription = client.await.unwrap();
    assert!(matches!(
        subscription.source.status,
        SourceStatus::Incomplete(_)
    ));
    assert_eq!(subscription.events[0].event().id, roster.event().id);
    assert!(!matches!(server.next().await, Some(Ok(_))));
}
