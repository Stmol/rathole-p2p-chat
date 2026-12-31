use super::*;
use nostr::{
    event::{EventBuilder, FinalizeEvent, Tag},
    key::Keys,
};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_tungstenite::{accept_hdr_async, tungstenite::handshake::server::Request};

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
