use std::{sync::atomic::Ordering, time::Duration};

use iroh::{Endpoint, EndpointAddr, SecretKey, TransportAddr, endpoint::presets};
use tokio::sync::{mpsc, oneshot};

use super::framing::{read_document, write_document};
use super::transport::{
    exhaust_inbound_handler_budget, exhaust_inbound_session_budget, inbound_handler_budget,
    inbound_session_budget, set_test_route,
};
use super::{
    CHAT_ALPN, ChatClient, ChatTransport, ChatTransportConfig, DeliveryError, DialRetryPolicy,
    INBOUND_STREAM_TIMEOUT, IncomingText, IrohPathMode, MAX_OUTBOUND_DIALS,
    OUTGOING_QUEUE_CAPACITY, PeerConnectionEvent,
};
use crate::domain::connection::{ContactConnectionState, SelectedPathKind};
use crate::domain::contact::{ContactId, Grant, GrantId};
use crate::domain::identity::PeerId;
use crate::network::identity::peer_id_from_secret;
use crate::protocol::{
    ChatFrame, MAX_FRAME_BYTES, MAX_TEXT_BYTES, MessageId, RejectionCode, ValidationError,
    WireEnvelope,
};
use iroh::EndpointId;

pub(super) fn permission(contact: i64, id: i64) -> Grant {
    Grant {
        contact: ContactId::new(contact).unwrap(),
        id: GrantId::new(id).unwrap(),
    }
}

pub(super) fn grant() -> Grant {
    permission(1, 1)
}

struct TestPeer {
    peer_id: PeerId,
    endpoint_id: EndpointId,
    transport: ChatTransport,
    client: ChatClient,
    incoming: mpsc::Receiver<IncomingText>,
    connection_events: mpsc::UnboundedReceiver<PeerConnectionEvent>,
}

fn handshake_transport_config() -> ChatTransportConfig {
    ChatTransportConfig {
        dial_timeout: Duration::from_secs(5),
        ..Default::default()
    }
}

async fn local_peer(secret: SecretKey, contacts: impl IntoIterator<Item = PeerId>) -> TestPeer {
    local_peer_with_config(secret, contacts, handshake_transport_config()).await
}

async fn local_peer_with_config(
    secret: SecretKey,
    contacts: impl IntoIterator<Item = PeerId>,
    config: ChatTransportConfig,
) -> TestPeer {
    let peer_id = peer_id_from_secret(&secret);
    let endpoint_id = secret.public();
    let (transport, client, incoming, connection_events) = ChatTransport::start_with_config(
        secret,
        contacts.into_iter().map(|peer| (peer, grant())),
        config,
        Vec::new(),
    )
    .await
    .unwrap();
    TestPeer {
        peer_id,
        endpoint_id,
        transport,
        client,
        incoming,
        connection_events,
    }
}

async fn wait_for_peer_state(peer: &TestPeer, remote: &PeerId, expected: ContactConnectionState) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if peer.client.connection_state(remote, grant()).await == Some(expected) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {expected:?} for {remote:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_for_connection_event(
    events: &mut mpsc::UnboundedReceiver<PeerConnectionEvent>,
    peer_id: &PeerId,
    expected: ContactConnectionState,
) -> PeerConnectionEvent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("timed out waiting for connection event")
            .expect("connection event channel closed");
        if &event.peer_id == peer_id && event.state == expected {
            return event;
        }
    }
}

async fn direct_loopback_addr(transport: &ChatTransport) -> EndpointAddr {
    direct_loopback_endpoint_addr(transport.endpoint()).await
}

pub(super) async fn direct_loopback_endpoint_addr(endpoint: &Endpoint) -> EndpointAddr {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let mut addr = endpoint.addr();
        addr.addrs.retain(|transport_addr| {
            matches!(
                transport_addr,
                TransportAddr::Ip(socket) if socket.ip().is_loopback()
            )
        });
        if addr.ip_addrs().next().is_some() {
            return addr;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for local direct addresses"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Verifies an invalid inbound stream receives no application receipt.
///
/// Delivery policy resets protocol failures, so Iroh may report either a reset
/// transport error or an early end of stream. Both are failures to receive an
/// `Accepted` or `Rejected` document and are therefore the required outcome.
async fn assert_invalid_stream_has_no_receipt(recv: &mut iroh::endpoint::RecvStream) {
    let result = tokio::time::timeout(Duration::from_secs(2), read_document(recv)).await;
    assert!(
        matches!(result, Ok(Err(_))),
        "invalid inbound stream unexpectedly received a receipt: {result:?}"
    );
}

async fn connect_test_routes(alice: &TestPeer, bob: &TestPeer) {
    let alice_addr = direct_loopback_addr(&alice.transport).await;
    let bob_addr = direct_loopback_addr(&bob.transport).await;
    set_test_route(alice.transport.inner(), bob.endpoint_id, bob_addr).await;
    set_test_route(bob.transport.inner(), alice.endpoint_id, alice_addr).await;
}

/// Authorize the dialer without starting a competing outbound handshake.
async fn allow_inbound_only(listener: &TestPeer, dialer: &TestPeer) {
    listener
        .transport
        .inner()
        .contacts
        .replace([(dialer.peer_id.clone(), grant())])
        .await
        .unwrap();
}

/// Returns a transport config with a fast but still bounded recovery schedule.
///
/// Recovery tests shorten every delay rather than changing production values, so
/// the shipped [`DialRetryPolicy`] remains the only user-facing contract.
fn retry_config() -> ChatTransportConfig {
    ChatTransportConfig {
        dial_timeout: Duration::from_millis(100),
        retry: DialRetryPolicy {
            initial_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(50),
            reconnect_delay: Duration::from_millis(10),
            transport_ready_timeout: Duration::from_millis(20),
        },
        ..Default::default()
    }
}

/// Returns a transport config whose first scheduled retry is effectively never.
///
/// Used by tests that assert an exact attempt count or that an explicit request —
/// not the schedule — caused the next attempt.
fn deferred_retry_config() -> ChatTransportConfig {
    ChatTransportConfig {
        dial_timeout: Duration::from_millis(100),
        retry: DialRetryPolicy {
            initial_backoff: Duration::from_secs(30),
            max_backoff: Duration::from_secs(30),
            reconnect_delay: Duration::from_secs(30),
            transport_ready_timeout: Duration::from_millis(20),
        },
        ..Default::default()
    }
}

/// Returns an [`EndpointAddr`] whose only address has no listener.
///
/// The port is bound and immediately released, so a dial reaches a closed port on
/// loopback and fails fast without leaving a listener behind.
async fn unreachable_addr(endpoint_id: EndpointId) -> EndpointAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    EndpointAddr::from_parts(endpoint_id, vec![TransportAddr::Ip(addr)])
}

/// Waits until the transport has recorded at least `expected` dial attempts.
async fn wait_for_dial_attempts(peer: &TestPeer, expected: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let attempts = peer.transport.dial_attempt_count();
        if attempts >= expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {expected} dial attempts; observed {attempts}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Waits until a session has retained at least one direct-path candidate.
async fn wait_for_standby_hold(transport: &ChatTransport) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let retained = transport.standby_connection_count();
        if retained >= 1 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for a retained direct-path candidate"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Waits until every retained candidate has been released.
async fn wait_for_standby_release(transport: &ChatTransport) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let active = transport.standby_active_count();
        if active == 0 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {active} retained candidate(s) to be released"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Waits until the stall detector has retired at least `expected` connections.
async fn wait_for_path_stall_retirements(transport: &ChatTransport, expected: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let retirements = transport.path_stall_retirement_count();
        if retirements >= expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {expected} path-stall retirement(s); observed {retirements}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Orders two device secrets so that the first is the preferred dialer.
///
/// The session keeps exactly one connection by preferring the lower endpoint id
/// as the outbound side. A recovery test must therefore make the peer under test
/// the lower id, otherwise the passive peer would drain the connection the active
/// peer just established and never report `Connected`.
fn order_dialer_first(first: SecretKey, second: SecretKey) -> (SecretKey, SecretKey) {
    if first.public() < second.public() {
        (first, second)
    } else {
        (second, first)
    }
}

async fn local_pair() -> (TestPeer, TestPeer) {
    let alice_secret = SecretKey::from_bytes(&[51; 32]);
    let bob_secret = SecretKey::from_bytes(&[52; 32]);
    let alice_id = peer_id_from_secret(&alice_secret);
    let bob_id = peer_id_from_secret(&bob_secret);

    let alice = local_peer(alice_secret, []).await;
    let bob = local_peer(bob_secret, []).await;
    connect_test_routes(&alice, &bob).await;
    alice
        .transport
        .replace_contacts([(bob_id.clone(), grant())])
        .await
        .unwrap();
    bob.transport
        .replace_contacts([(alice_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&alice, &bob_id, ContactConnectionState::Connected).await;
    wait_for_peer_state(&bob, &alice_id, ContactConnectionState::Connected).await;
    (alice, bob)
}

#[tokio::test]
async fn connected_session_emits_selected_path_diagnostics_and_preserves_duration() {
    let (mut alice, bob) = local_pair().await;

    let connected = wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    assert!(connected.connected_since.is_some());
    // Direct loopback routes typically select an IP path; accept relay/custom too
    // as long as the diagnostic is populated from a live snapshot.
    assert!(
        matches!(
            connected.selected_path.kind,
            crate::domain::connection::SelectedPathKind::DirectIp
                | crate::domain::connection::SelectedPathKind::Relay
                | crate::domain::connection::SelectedPathKind::Custom
                | crate::domain::connection::SelectedPathKind::Unknown
        ),
        "unexpected path kind: {:?}",
        connected.selected_path.kind
    );
    if connected.selected_path.kind != crate::domain::connection::SelectedPathKind::Unknown {
        let address = connected
            .selected_path
            .remote_address
            .as_deref()
            .expect("selected path should expose a remote address");
        assert!(
            address.starts_with("ip:")
                || address.starts_with("relay:")
                || address.starts_with("custom:"),
            "unexpected address format: {address}"
        );
    }

    let first_since = connected.connected_since;

    // Drain any immediate path-refresh events and ensure the logical timestamp is reused.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while let Ok(Some(event)) =
        tokio::time::timeout_at(deadline, alice.connection_events.recv()).await
    {
        if event.state == ContactConnectionState::Connected {
            assert_eq!(event.connected_since, first_since);
        }
    }

    // Query API remains state-only.
    assert_eq!(
        alice.client.connection_state(&bob.peer_id, grant()).await,
        Some(ContactConnectionState::Connected)
    );

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn connected_session_admits_first_message_without_path_kind_gate() {
    let (alice, mut bob) = local_pair().await;

    // Connected is sufficient for admission; send_text does not wait for DirectIp.
    assert_eq!(
        alice.client.connection_state(&bob.peer_id, grant()).await,
        Some(ContactConnectionState::Connected)
    );
    let handle = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "first without path gate")
        .await
        .expect("connected session should admit send without waiting for DirectIp");
    let incoming = tokio::time::timeout(Duration::from_secs(5), bob.incoming.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incoming.message_id, handle.message_id);
    assert_eq!(handle.wait().await.unwrap().message_id, incoming.message_id);

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn active_delivery_keeps_single_outcome_through_path_refreshes() {
    let (mut alice, mut bob) = local_pair().await;
    let first_since = wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await
    .connected_since;

    let recv = tokio::spawn(async move { bob.incoming.recv().await });
    let handle = alice
        .client
        .send_text(
            bob.peer_id.clone(),
            grant(),
            "in flight during path refresh",
        )
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(50), alice.connection_events.recv()).await
        {
            assert_ne!(event.state, ContactConnectionState::NotConnected);
            if event.state == ContactConnectionState::Connected {
                assert_eq!(event.connected_since, first_since);
            }
        }
    }

    let incoming = recv.await.unwrap().unwrap();
    let receipt = handle.wait().await.unwrap();
    assert_eq!(receipt.message_id, incoming.message_id);
    assert_eq!(
        alice.client.connection_state(&bob.peer_id, grant()).await,
        Some(ContactConnectionState::Connected)
    );

    alice.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn path_refreshes_preserve_connected_since_across_kind_changes() {
    let (mut alice, bob) = local_pair().await;
    let first_since = wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await
    .connected_since;

    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while let Ok(Some(event)) =
        tokio::time::timeout_at(deadline, alice.connection_events.recv()).await
    {
        if event.state == ContactConnectionState::Connected {
            assert_eq!(event.connected_since, first_since);
        }
    }

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn authorised_contacts_exchange_unicode_text_and_an_ack() {
    let (alice, mut bob) = local_pair().await;

    let handle = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "Привет, 👋\nRathole")
        .await
        .unwrap();
    let incoming = tokio::time::timeout(Duration::from_secs(5), bob.incoming.recv())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(incoming.peer_id, alice.peer_id);
    assert_eq!(incoming.grant, grant());
    assert_eq!(handle.peer_id, bob.peer_id);
    assert_eq!(handle.grant, grant());
    assert_eq!(incoming.body, "Привет, 👋\nRathole");
    assert_eq!(incoming.message_id, handle.message_id);
    assert_eq!(handle.wait().await.unwrap().message_id, incoming.message_id);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), bob.incoming.recv())
            .await
            .is_err(),
        "one inbound Text must publish exactly one IncomingText"
    );

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn subsequent_delivery_after_idle_keeps_the_connection_alive() {
    let (alice, mut bob) = local_pair().await;
    let first = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "before idle")
        .await
        .unwrap();
    let first_message_id = first.message_id;
    assert_eq!(bob.incoming.recv().await.unwrap().body, "before idle");
    let first_receipt = first.wait().await.unwrap();
    assert_eq!(first_receipt.message_id, first_message_id);
    assert_eq!(
        alice.client.connection_state(&bob.peer_id, grant()).await,
        Some(ContactConnectionState::Connected),
        "a matching Accepted receipt must leave the primary connection reusable"
    );

    tokio::time::sleep(INBOUND_STREAM_TIMEOUT + Duration::from_millis(250)).await;

    let second = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "after idle")
        .await
        .unwrap();
    let second_message_id = second.message_id;
    assert_eq!(bob.incoming.recv().await.unwrap().body, "after idle");
    assert_eq!(second.wait().await.unwrap().message_id, second_message_id);

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn receipt_survives_slow_remote_read() {
    let sender_secret = SecretKey::from_bytes(&[103; 32]);
    let receiver_secret = SecretKey::from_bytes(&[104; 32]);
    let sender_id = peer_id_from_secret(&sender_secret);
    let mut receiver = local_peer(receiver_secret, [sender_id.clone()]).await;
    let sender = raw_endpoint(sender_secret).await;
    let connection = sender
        .connect(direct_loopback_addr(&receiver.transport).await, CHAT_ALPN)
        .await
        .unwrap();
    let message_id = MessageId::new([105; 16]);
    let (mut send, mut recv) = connection.open_bi().await.unwrap();
    write_document(
        &mut send,
        &WireEnvelope::new(ChatFrame::text(message_id, 1, "slow receipt").unwrap()),
    )
    .await
    .unwrap();
    send.finish().unwrap();

    let incoming = tokio::time::timeout(Duration::from_secs(2), receiver.incoming.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incoming.message_id, message_id);
    tokio::time::sleep(INBOUND_STREAM_TIMEOUT + Duration::from_secs(1)).await;
    let receipt = tokio::time::timeout(Duration::from_secs(2), read_document(&mut recv))
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(receipt.frame, ChatFrame::Accepted { message_id: id, .. } if id == message_id)
    );

    sender.close().await;
    receiver.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn one_peer_session_preserves_queue_order_across_two_message_streams() {
    let (alice, mut bob) = local_pair().await;
    let first = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "first")
        .await
        .unwrap();
    let second = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "second")
        .await
        .unwrap();

    assert_eq!(bob.incoming.recv().await.unwrap().body, "first");
    assert_eq!(bob.incoming.recv().await.unwrap().body, "second");
    first.wait().await.unwrap();
    second.wait().await.unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn unauthorised_sender_gets_unknown_contact_without_delivery() {
    let (mut alice, bob) = local_pair().await;
    // Update only the live allowlist: `replace_contacts` intentionally tears
    // down removed sessions, while this test must exercise the exchange-time
    // authorisation callback on an otherwise healthy accepted connection.
    alice.transport.inner().contacts.replace([]).await.unwrap();

    let result = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "not authorised by Alice")
        .await
        .unwrap()
        .wait()
        .await;
    assert!(matches!(
        result,
        Err(DeliveryError::Rejected(RejectionCode::UnknownContact))
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), alice.incoming.recv())
            .await
            .is_err()
    );
    assert_eq!(
        bob.client.connection_state(&alice.peer_id, grant()).await,
        Some(ContactConnectionState::Connected),
        "a rejected stream must not close its healthy peer connection"
    );

    alice
        .transport
        .inner()
        .contacts
        .replace([(bob.peer_id.clone(), grant())])
        .await
        .unwrap();
    let accepted = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "connection remains usable")
        .await
        .unwrap();
    let incoming = tokio::time::timeout(Duration::from_secs(2), alice.incoming.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incoming.message_id, accepted.message_id);
    assert_eq!(
        accepted.wait().await.unwrap().message_id,
        incoming.message_id
    );

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn oversized_body_fails_before_transport_work() {
    let (alice, bob) = local_pair().await;
    assert!(matches!(
        alice
            .client
            .send_text(bob.peer_id, grant(), "x".repeat(MAX_TEXT_BYTES + 1))
            .await,
        Err(DeliveryError::Validation(ValidationError::TextTooLarge))
    ));
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn simultaneous_bidirectional_sends_are_delivered_without_global_order_claim() {
    let (mut alice, mut bob) = local_pair().await;
    let alice_handle = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "from Alice")
        .await
        .unwrap();
    let bob_handle = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "from Bob")
        .await
        .unwrap();

    assert_eq!(alice.incoming.recv().await.unwrap().body, "from Bob");
    assert_eq!(bob.incoming.recv().await.unwrap().body, "from Alice");
    alice_handle.wait().await.unwrap();
    bob_handle.wait().await.unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn reply_can_start_before_the_first_delivery_handle_settles() {
    let (mut alice, mut bob) = local_pair().await;
    let first = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "from Alice")
        .await
        .unwrap();

    assert_eq!(bob.incoming.recv().await.unwrap().body, "from Alice");
    let reply = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "from Bob")
        .await
        .unwrap();
    assert_eq!(alice.incoming.recv().await.unwrap().body, "from Bob");

    first.wait().await.unwrap();
    reply.wait().await.unwrap();
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn sequential_reply_works_after_alice_establishes_connection() {
    let (mut alice, mut bob) = local_pair().await;

    let first = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "from Alice")
        .await
        .unwrap();

    assert_eq!(bob.incoming.recv().await.unwrap().body, "from Alice");
    first.wait().await.unwrap();

    let reply = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "from Bob")
        .await
        .unwrap();

    let incoming = tokio::time::timeout(Duration::from_secs(2), alice.incoming.recv())
        .await
        .expect("reply should reach Alice")
        .expect("Alice incoming channel should remain open");

    assert_eq!(incoming.body, "from Bob");
    reply.wait().await.unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn sequential_reply_works_after_bob_establishes_connection() {
    let (mut alice, mut bob) = local_pair().await;

    let first = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "from Bob")
        .await
        .unwrap();

    assert_eq!(alice.incoming.recv().await.unwrap().body, "from Bob");
    first.wait().await.unwrap();

    let reply = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "from Alice")
        .await
        .unwrap();

    let incoming = tokio::time::timeout(Duration::from_secs(2), bob.incoming.recv())
        .await
        .expect("reply should reach Bob")
        .expect("Bob incoming channel should remain open");

    assert_eq!(incoming.body, "from Alice");
    reply.wait().await.unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn incoming_backpressure_holds_the_sixty_fifth_accepted() {
    let (alice, mut bob) = local_pair().await;

    let mut completed = Vec::new();
    for index in 0..64 {
        let handle = alice
            .client
            .send_text(bob.peer_id.clone(), grant(), format!("queued-{index}"))
            .await
            .unwrap();
        completed.push(handle);
    }
    for handle in completed {
        tokio::time::timeout(Duration::from_secs(10), handle.wait())
            .await
            .expect("delivery within timeout")
            .unwrap();
    }

    let blocked = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "blocked-65")
        .await
        .unwrap();
    let wait_task = tokio::spawn(async move { blocked.wait().await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!wait_task.is_finished());

    let _ = bob.incoming.recv().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), wait_task)
        .await
        .expect("65th delivery unblocked")
        .unwrap()
        .unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_failed_cleanup_cannot_restore_an_old_grant_or_retire_its_replacement() {
    let (mut alice, bob) = local_pair().await;
    let connected = wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    assert_eq!(connected.grant, grant());
    let attempts = alice.transport.dial_attempt_count();
    alice
        .transport
        .replace_contacts([(bob.peer_id.clone(), grant())])
        .await
        .unwrap();
    assert_eq!(
        alice.client.connection_state(&bob.peer_id, grant()).await,
        Some(ContactConnectionState::Connected)
    );
    assert_eq!(alice.transport.dial_attempt_count(), attempts);

    alice
        .transport
        .abort_session_for_test(bob.endpoint_id)
        .await;
    let replacement = permission(1, 2);
    assert!(matches!(
        alice
            .transport
            .replace_contacts([(bob.peer_id.clone(), replacement)])
            .await,
        Err(super::ChatStartError::Shutdown(_))
    ));
    assert!(matches!(
        alice
            .client
            .send_text(bob.peer_id.clone(), grant(), "stale")
            .await,
        Err(DeliveryError::NotAContact)
    ));
    assert!(
        alice
            .client
            .connection_state(&bob.peer_id, replacement)
            .await
            .is_some()
    );
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn removing_contact_after_delivery_blocks_the_next_send() {
    let (alice, mut bob) = local_pair().await;
    let handle = alice
        .client
        .send_text(bob.peer_id.clone(), grant(), "once")
        .await
        .unwrap();
    assert_eq!(bob.incoming.recv().await.unwrap().body, "once");
    handle.wait().await.unwrap();

    alice.transport.replace_contacts([]).await.unwrap();
    assert!(matches!(
        alice
            .client
            .send_text(bob.peer_id.clone(), grant(), "twice")
            .await,
        Err(DeliveryError::NotAContact)
    ));

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn oversized_declared_length_produces_no_incoming_message() {
    let alice_secret = SecretKey::from_bytes(&[71; 32]);
    let bob_secret = SecretKey::from_bytes(&[72; 32]);
    let alice_id = peer_id_from_secret(&alice_secret);
    let mut bob = local_peer(bob_secret, [alice_id]).await;

    let alice = raw_endpoint(alice_secret).await;

    let bob_addr = direct_loopback_addr(&bob.transport).await;
    let connection = alice.connect(bob_addr, CHAT_ALPN).await.unwrap();
    let (mut send, mut recv) = connection.open_bi().await.unwrap();
    let oversized = ((MAX_FRAME_BYTES as u32) + 1).to_be_bytes();
    tokio::io::AsyncWriteExt::write_all(&mut send, &oversized)
        .await
        .unwrap();
    let _ = send.finish();
    assert_invalid_stream_has_no_receipt(&mut recv).await;

    assert!(
        tokio::time::timeout(Duration::from_millis(200), bob.incoming.recv())
            .await
            .is_err()
    );

    alice.close().await;
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn malformed_and_trailing_inbound_streams_reset_without_receipts() {
    let alice_secret = SecretKey::from_bytes(&[73; 32]);
    let bob_secret = SecretKey::from_bytes(&[74; 32]);
    let alice_id = peer_id_from_secret(&alice_secret);
    let mut bob = local_peer(bob_secret, [alice_id]).await;
    let alice = raw_endpoint(alice_secret).await;
    let connection = alice
        .connect(direct_loopback_addr(&bob.transport).await, CHAT_ALPN)
        .await
        .unwrap();

    let (mut malformed_send, mut malformed_recv) = connection.open_bi().await.unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut malformed_send, &[0, 0, 0, 1, 0xff])
        .await
        .unwrap();
    malformed_send.finish().unwrap();
    assert_invalid_stream_has_no_receipt(&mut malformed_recv).await;

    let (mut trailing_send, mut trailing_recv) = connection.open_bi().await.unwrap();
    write_document(
        &mut trailing_send,
        &WireEnvelope::new(ChatFrame::text(MessageId::new([75; 16]), 1, "first").unwrap()),
    )
    .await
    .unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut trailing_send, b"trailing")
        .await
        .unwrap();
    trailing_send.finish().unwrap();
    assert_invalid_stream_has_no_receipt(&mut trailing_recv).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(200), bob.incoming.recv())
            .await
            .is_err(),
        "invalid streams must not publish IncomingText"
    );

    // A valid stream following both resets demonstrates that only each stream,
    // rather than the accepted connection, was terminated.
    let message_id = MessageId::new([76; 16]);
    let (mut valid_send, mut valid_recv) = connection.open_bi().await.unwrap();
    write_document(
        &mut valid_send,
        &WireEnvelope::new(ChatFrame::text(message_id, 2, "after reset").unwrap()),
    )
    .await
    .unwrap();
    valid_send.finish().unwrap();
    let incoming = tokio::time::timeout(Duration::from_secs(2), bob.incoming.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incoming.message_id, message_id);
    let receipt = read_document(&mut valid_recv).await.unwrap();
    assert!(matches!(
        receipt.frame,
        ChatFrame::Accepted {
            message_id: received_id,
            ..
        } if received_id == message_id
    ));

    alice.close().await;
    bob.transport.shutdown().await.unwrap();
}

/// A loopback peer whose application receipts are controlled by the test.
async fn raw_endpoint(secret: SecretKey) -> Endpoint {
    Endpoint::builder(presets::N0)
        .secret_key(secret)
        .alpns(vec![CHAT_ALPN.to_vec()])
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .bind()
        .await
        .unwrap()
}

#[tokio::test]
async fn lost_receipt_does_not_replay_on_the_recovered_connection() {
    let secret = SecretKey::generate();
    let peer = peer_id_from_secret(&secret);
    let listener = raw_endpoint(secret).await;
    let mut alice = local_peer(SecretKey::generate(), []).await;
    set_test_route(
        alice.transport.inner(),
        listener.id(),
        direct_loopback_endpoint_addr(&listener).await,
    )
    .await;
    alice
        .transport
        .replace_contacts([(peer.clone(), grant())])
        .await
        .unwrap();
    let scenario = async {
        let connection = listener.accept().await.unwrap().await.unwrap();
        wait_for_connection_event(
            &mut alice.connection_events,
            &peer,
            ContactConnectionState::Connected,
        )
        .await;
        let handle = alice
            .client
            .send_text(peer.clone(), grant(), "once")
            .await
            .unwrap();
        let (_send, mut recv) = connection.accept_bi().await.unwrap();
        let frame = read_document(&mut recv).await.unwrap().frame;
        assert!(matches!(frame, ChatFrame::Text{message_id,..} if message_id==handle.message_id));
        connection.close(0u32.into(), b"lost receipt");
        assert!(matches!(
            handle.wait().await,
            Err(DeliveryError::Transport(_) | DeliveryError::TimedOut)
        ));
        let recovered = listener.accept().await.unwrap().await.unwrap();
        wait_for_connection_event(
            &mut alice.connection_events,
            &peer,
            ContactConnectionState::NotConnected,
        )
        .await;
        wait_for_connection_event(
            &mut alice.connection_events,
            &peer,
            ContactConnectionState::Connected,
        )
        .await;
        let next = alice
            .client
            .send_text(peer, grant(), "manual")
            .await
            .unwrap();
        let (mut send, mut recv) = recovered.accept_bi().await.unwrap();
        let frame = read_document(&mut recv).await.unwrap().frame;
        assert!(matches!(frame, ChatFrame::Text{message_id,..} if message_id==next.message_id));
        write_document(
            &mut send,
            &WireEnvelope::new(ChatFrame::accepted(next.message_id, 1)),
        )
        .await
        .unwrap();
        send.finish().unwrap();
        next.wait().await.unwrap();
        assert_eq!(alice.transport.delivery_connection_ids().len(), 2);
    };
    tokio::time::timeout(Duration::from_secs(5), scenario)
        .await
        .unwrap();
    alice.transport.shutdown().await.unwrap();
    listener.close().await;
}

#[tokio::test]
async fn wrong_receipt_frame_resets_only_the_stream_and_keeps_the_session() {
    let bob_secret = SecretKey::from_bytes(&[82; 32]);
    let alice_secret = SecretKey::from_bytes(&[81; 32]);
    let bob_peer_id = peer_id_from_secret(&bob_secret);

    let bob = raw_endpoint(bob_secret).await;
    let bob_endpoint_id = bob.id();

    let accept = {
        let bob = bob.clone();
        tokio::spawn(async move {
            let incoming = bob.accept().await.unwrap();
            let connection = incoming.await.unwrap();
            let (mut send, mut recv) = connection.accept_bi().await.unwrap();
            let envelope = read_document(&mut recv).await.unwrap();
            assert!(matches!(envelope.frame, ChatFrame::Text { .. }));
            // An Accepted receipt for another delivery violates the exchange
            // correlation contract and must reset only this bidi stream.
            let bogus = WireEnvelope::new(ChatFrame::accepted(MessageId::new([9; 16]), 0));
            write_document(&mut send, &bogus).await.unwrap();
            send.finish().unwrap();
            // Keep the connection alive until the peer has read the reply.
            let _ = send.stopped().await;
            let (mut send, mut recv) = connection.accept_bi().await.unwrap();
            let envelope = read_document(&mut recv).await.unwrap();
            let ChatFrame::Text { message_id, .. } = envelope.frame else {
                panic!("expected text");
            };
            let accepted = WireEnvelope::new(ChatFrame::accepted(message_id, 1));
            write_document(&mut send, &accepted).await.unwrap();
            send.finish().unwrap();
            let _ = send.stopped().await;
            connection
        })
    };

    let alice = local_peer(alice_secret, []).await;
    let bob_addr = direct_loopback_endpoint_addr(&bob).await;
    set_test_route(alice.transport.inner(), bob_endpoint_id, bob_addr).await;
    alice
        .transport
        .replace_contacts([(bob_peer_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&alice, &bob_peer_id, ContactConnectionState::Connected).await;

    let result = alice
        .client
        .send_text(bob_peer_id.clone(), grant(), "hello")
        .await
        .unwrap()
        .wait()
        .await;
    assert!(
        matches!(result, Err(DeliveryError::ProtocolViolation)),
        "unexpected delivery result: {result:?}"
    );
    let second = alice
        .client
        .send_text(bob_peer_id, grant(), "again")
        .await
        .unwrap()
        .wait()
        .await;
    assert!(second.is_ok());
    accept.await.unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.close().await;
}

#[tokio::test]
async fn removing_contact_cancels_queued_outbound_deliveries() {
    let alice_secret = SecretKey::from_bytes(&[83; 32]);
    let bob_secret = SecretKey::from_bytes(&[84; 32]);
    let bob_peer_id = peer_id_from_secret(&bob_secret);
    let bob_endpoint_id = bob_secret.public();

    let alice = local_peer(alice_secret, []).await;
    let bob = raw_endpoint(bob_secret).await;
    set_test_route(
        alice.transport.inner(),
        bob_endpoint_id,
        direct_loopback_endpoint_addr(&bob).await,
    )
    .await;

    let (first_delivery_seen_tx, first_delivery_seen_rx) = oneshot::channel();
    let (release_blocked_stream_tx, release_blocked_stream_rx) = oneshot::channel::<()>();
    let accept_first = {
        let bob = bob.clone();
        tokio::spawn(async move {
            let incoming = bob.accept().await.expect("first incoming connection");
            let connection = incoming.await.expect("first connection");
            let (_send, mut recv) = connection.accept_bi().await.expect("first bidi stream");
            let envelope = read_document(&mut recv).await.expect("first text frame");
            assert!(matches!(envelope.frame, ChatFrame::Text { .. }));
            let _ = first_delivery_seen_tx.send(());
            let _ = release_blocked_stream_rx.await;
            connection.close(0u32.into(), b"test done");
        })
    };

    alice
        .transport
        .replace_contacts([(bob_peer_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&alice, &bob_peer_id, ContactConnectionState::Connected).await;

    let blocked = alice
        .client
        .send_text(bob_peer_id.clone(), grant(), "blocked-first")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), first_delivery_seen_rx)
        .await
        .expect("first delivery should reach the remote peer")
        .unwrap();

    let mut queued = Vec::with_capacity(OUTGOING_QUEUE_CAPACITY);
    for index in 0..OUTGOING_QUEUE_CAPACITY {
        queued.push(
            alice
                .client
                .send_text(bob_peer_id.clone(), grant(), format!("queued-{index}"))
                .await
                .unwrap(),
        );
    }

    alice.transport.replace_contacts([]).await.unwrap();

    for handle in queued {
        assert!(matches!(
            handle.wait().await,
            Err(DeliveryError::NotAContact)
        ));
    }
    assert!(
        blocked.wait().await.is_err(),
        "revoking a contact should also settle the in-flight delivery"
    );
    assert!(matches!(
        alice
            .client
            .send_text(bob_peer_id.clone(), grant(), "blocked-next")
            .await,
        Err(DeliveryError::NotAContact)
    ));

    let _ = release_blocked_stream_tx.send(());
    accept_first.await.unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.close().await;
}

#[tokio::test]
async fn outbound_queue_full_returns_immediately() {
    let alice_secret = SecretKey::from_bytes(&[85; 32]);
    let bob_secret = SecretKey::from_bytes(&[86; 32]);
    let bob_peer_id = peer_id_from_secret(&bob_secret);
    let bob_endpoint_id = bob_secret.public();

    let alice = local_peer(alice_secret, []).await;
    let bob = raw_endpoint(bob_secret).await;
    set_test_route(
        alice.transport.inner(),
        bob_endpoint_id,
        direct_loopback_endpoint_addr(&bob).await,
    )
    .await;

    let (first_delivery_seen_tx, first_delivery_seen_rx) = oneshot::channel();
    let (release_blocked_stream_tx, release_blocked_stream_rx) = oneshot::channel::<()>();
    let accept_first = {
        let bob = bob.clone();
        tokio::spawn(async move {
            let incoming = bob.accept().await.expect("incoming connection");
            let connection = incoming.await.expect("connection");
            let (_send, mut recv) = connection.accept_bi().await.expect("bidi stream");
            let _ = read_document(&mut recv).await.expect("text frame");
            let _ = first_delivery_seen_tx.send(());
            let _ = release_blocked_stream_rx.await;
            connection.close(0u32.into(), b"test done");
        })
    };

    alice
        .transport
        .replace_contacts([(bob_peer_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&alice, &bob_peer_id, ContactConnectionState::Connected).await;

    alice
        .client
        .send_text(bob_peer_id.clone(), grant(), "active")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), first_delivery_seen_rx)
        .await
        .expect("active delivery should reach remote")
        .unwrap();

    for index in 0..OUTGOING_QUEUE_CAPACITY {
        alice
            .client
            .send_text(bob_peer_id.clone(), grant(), format!("fill-out-{index}"))
            .await
            .unwrap();
    }

    assert!(matches!(
        alice
            .client
            .send_text(bob_peer_id.clone(), grant(), "overflow")
            .await,
        Err(DeliveryError::QueueFull)
    ));

    let _ = release_blocked_stream_tx.send(());
    accept_first.await.unwrap();
    alice.transport.shutdown().await.unwrap();
    bob.close().await;
}

/// A failed dial must be retried, and the session must recover on its own once
/// the peer becomes reachable again.
///
/// Both directions of the test route start unreachable, so the successful
/// connection can only come from the retry loop under test rather than from an
/// inbound dial by the remote peer.
#[tokio::test]
async fn failed_dial_is_retried_until_the_peer_becomes_reachable() {
    let (dialer_secret, listener_secret) = order_dialer_first(
        SecretKey::from_bytes(&[93; 32]),
        SecretKey::from_bytes(&[94; 32]),
    );
    let dialer_id = peer_id_from_secret(&dialer_secret);
    let listener_id = peer_id_from_secret(&listener_secret);
    let listener_endpoint_id = listener_secret.public();

    let dialer = local_peer_with_config(dialer_secret, [], retry_config()).await;
    let listener =
        local_peer_with_config(listener_secret, [dialer_id.clone()], retry_config()).await;
    let listener_addr = direct_loopback_addr(&listener.transport).await;

    set_test_route(
        dialer.transport.inner(),
        listener_endpoint_id,
        unreachable_addr(listener_endpoint_id).await,
    )
    .await;
    set_test_route(
        listener.transport.inner(),
        dialer.endpoint_id,
        unreachable_addr(dialer.endpoint_id).await,
    )
    .await;

    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::NotConnected).await;
    wait_for_dial_attempts(&dialer, 2).await;

    // Make the listener reachable. The dialer must connect without further
    // prompting, purely from its own recovery schedule.
    set_test_route(
        dialer.transport.inner(),
        listener_endpoint_id,
        listener_addr,
    )
    .await;
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::Connected).await;

    dialer.transport.shutdown().await.unwrap();
    listener.transport.shutdown().await.unwrap();
}

/// A failed dial must publish recovery diagnostics the UI can display.
#[tokio::test]
async fn failed_dial_publishes_retry_diagnostics() {
    let dialer_secret = SecretKey::from_bytes(&[97; 32]);
    let listener_secret = SecretKey::from_bytes(&[98; 32]);
    let listener_id = peer_id_from_secret(&listener_secret);
    let listener_endpoint_id = listener_secret.public();

    let mut dialer = local_peer_with_config(dialer_secret, [], retry_config()).await;
    set_test_route(
        dialer.transport.inner(),
        listener_endpoint_id,
        unreachable_addr(listener_endpoint_id).await,
    )
    .await;
    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();

    let event = wait_for_connection_event(
        &mut dialer.connection_events,
        &listener_id,
        ContactConnectionState::NotConnected,
    )
    .await;

    assert!(event.dial_failures >= 1, "a failed dial must be counted");
    assert!(
        event.next_dial_at.is_some(),
        "a failed dial must schedule the next attempt"
    );
    assert!(
        event.last_dial_error.is_some(),
        "a failed dial must retain its cause for diagnostics"
    );
    assert_eq!(event.selected_path.kind, SelectedPathKind::Unknown);

    dialer.transport.shutdown().await.unwrap();
}

/// Losing an established connection must trigger bounded outbound re-dialing.
#[tokio::test]
async fn lost_connection_triggers_redial() {
    let (dialer_secret, listener_secret) = order_dialer_first(
        SecretKey::from_bytes(&[95; 32]),
        SecretKey::from_bytes(&[96; 32]),
    );
    let dialer_id = peer_id_from_secret(&dialer_secret);
    let listener_id = peer_id_from_secret(&listener_secret);

    let dialer = local_peer_with_config(dialer_secret, [], retry_config()).await;
    let listener =
        local_peer_with_config(listener_secret, [dialer_id.clone()], retry_config()).await;
    connect_test_routes(&dialer, &listener).await;
    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::Connected).await;
    let attempts_while_connected = dialer.transport.dial_attempt_count();

    // Closing the remote endpoint drops the working connection. The dialer must
    // notice the loss and start re-dialing without any user action.
    listener.transport.shutdown().await.unwrap();
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::NotConnected).await;
    wait_for_dial_attempts(&dialer, attempts_while_connected + 1).await;

    dialer.transport.shutdown().await.unwrap();
}

/// Iroh starts a NAT-traversal round only from a client-side connection, so the
/// connection a session did not select must survive long enough for both peers to
/// attempt a direct path — and must still be released afterwards.
#[tokio::test]
async fn a_non_preferred_connection_is_retained_and_then_released() {
    // The direct-primary window is the grace period, so the hold is deliberately
    // longer than the grace to observe both.
    let candidate_grace = Duration::from_millis(300);
    let config = ChatTransportConfig {
        candidate_grace,
        standby_hold: Duration::from_millis(600),
        ..handshake_transport_config()
    };
    let alice_secret = SecretKey::from_bytes(&[121; 32]);
    let bob_secret = SecretKey::from_bytes(&[122; 32]);
    let alice_id = peer_id_from_secret(&alice_secret);
    let bob_id = peer_id_from_secret(&bob_secret);

    let alice = local_peer_with_config(alice_secret, [], config).await;
    let bob = local_peer_with_config(bob_secret, [], config).await;
    connect_test_routes(&alice, &bob).await;
    // The test endpoint has no relay path. Force the timed NAT hold on the
    // side responsible for releasing the duplicate.
    alice.transport.set_force_standby_retention(true);
    bob.transport.set_force_standby_retention(true);
    alice
        .transport
        .replace_contacts([(bob_id.clone(), grant())])
        .await
        .unwrap();
    bob.transport
        .replace_contacts([(alice_id.clone(), grant())])
        .await
        .unwrap();

    // Both peers dial on contact creation, so each side ends up with two
    // connections and retains the one it did not select.
    wait_for_standby_hold(&alice.transport).await;
    wait_for_standby_hold(&bob.transport).await;

    // A direct primary must not release a candidate younger than the grace
    // window: the snapshot may belong to a connection the transport is about to
    // abandon, and releasing it would remove the only connection that can punch.
    tokio::time::sleep(candidate_grace / 2).await;
    assert_eq!(alice.transport.standby_active_count(), 1);
    assert_eq!(bob.transport.standby_active_count(), 1);

    // The candidate is a temporary measure: it must leave the standby set once
    // the hold window expires.
    wait_for_standby_release(&alice.transport).await;
    wait_for_standby_release(&bob.transport).await;

    // Retaining a candidate must not disturb the session itself.
    wait_for_peer_state(&alice, &bob_id, ContactConnectionState::Connected).await;
    wait_for_peer_state(&bob, &alice_id, ContactConnectionState::Connected).await;

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// A stable selection must never be second-guessed: the promotion rule exists to
/// follow the transport when it moves the data path, not to trade connections on
/// a healthy session. Every promotion demotes the previous primary into the
/// standby set, so a spurious promotion surfaces as an extra hold.
#[tokio::test]
async fn a_stable_selection_never_promotes_a_candidate() {
    let config = ChatTransportConfig {
        candidate_grace: Duration::from_millis(300),
        standby_hold: Duration::from_secs(5),
        ..handshake_transport_config()
    };
    let alice_secret = SecretKey::from_bytes(&[129; 32]);
    let bob_secret = SecretKey::from_bytes(&[130; 32]);
    let alice_id = peer_id_from_secret(&alice_secret);
    let bob_id = peer_id_from_secret(&bob_secret);

    let alice = local_peer_with_config(alice_secret, [], config).await;
    let bob = local_peer_with_config(bob_secret, [], config).await;
    connect_test_routes(&alice, &bob).await;
    alice.transport.set_force_standby_retention(true);
    bob.transport.set_force_standby_retention(true);
    alice
        .transport
        .replace_contacts([(bob_id.clone(), grant())])
        .await
        .unwrap();
    bob.transport
        .replace_contacts([(alice_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_standby_hold(&alice.transport).await;
    wait_for_standby_hold(&bob.transport).await;
    wait_for_peer_state(&alice, &bob_id, ContactConnectionState::Connected).await;
    wait_for_peer_state(&bob, &alice_id, ContactConnectionState::Connected).await;

    // Many health ticks and path events pass here; the transport keeps the same
    // connection selected on loopback, so exactly one hold may be recorded.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(alice.transport.standby_connection_count(), 1);
    assert_eq!(bob.transport.standby_connection_count(), 1);

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// iroh moves its selected path to another connection without closing the first,
/// so closing the primary must promote a live candidate instead of tearing the
/// logical session down.
#[tokio::test]
async fn closed_primary_promotes_a_live_candidate_and_keeps_delivering() {
    // The candidate must outlive the primary close, so keep it held well past the
    // time the test needs to observe the promotion.
    let config = ChatTransportConfig {
        candidate_grace: Duration::from_secs(10),
        standby_hold: Duration::from_secs(10),
        ..handshake_transport_config()
    };
    let alice_secret = SecretKey::from_bytes(&[125; 32]);
    let bob_secret = SecretKey::from_bytes(&[126; 32]);
    let alice_id = peer_id_from_secret(&alice_secret);
    let bob_id = peer_id_from_secret(&bob_secret);

    let alice = local_peer_with_config(alice_secret, [], config).await;
    let mut bob = local_peer_with_config(bob_secret, [], config).await;
    connect_test_routes(&alice, &bob).await;
    alice.transport.set_force_standby_retention(true);
    bob.transport.set_force_standby_retention(true);
    alice
        .transport
        .replace_contacts([(bob_id.clone(), grant())])
        .await
        .unwrap();
    bob.transport
        .replace_contacts([(alice_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_standby_hold(&alice.transport).await;
    wait_for_peer_state(&alice, &bob_id, ContactConnectionState::Connected).await;

    // Closing the primary produces iroh's real ConnectionClosed event, which the
    // actor must answer by promoting the retained candidate.
    alice.transport.drop_primary_for_test(bob.endpoint_id).await;
    wait_for_standby_release(&alice.transport).await;

    // The logical session is unchanged: still Connected, on the promoted
    // connection.
    assert_eq!(
        alice.client.connection_state(&bob_id, grant()).await,
        Some(ContactConnectionState::Connected)
    );
    let handle = alice
        .client
        .send_text(bob_id.clone(), grant(), "after promotion")
        .await
        .unwrap();
    let incoming = tokio::time::timeout(Duration::from_secs(5), bob.incoming.recv())
        .await
        .expect("promoted connection must deliver")
        .unwrap();
    assert_eq!(incoming.body, "after promotion");
    handle.wait().await.unwrap();

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// An explicit reconnect must not be a no-op while a primary is alive: it retires
/// the live primary and starts a fresh attempt immediately.
#[tokio::test]
async fn explicit_reconnect_retires_a_live_primary_and_dials_again() {
    let (dialer_secret, listener_secret) = order_dialer_first(
        SecretKey::from_bytes(&[127; 32]),
        SecretKey::from_bytes(&[128; 32]),
    );
    let listener_id = peer_id_from_secret(&listener_secret);

    let config = ChatTransportConfig {
        candidate_grace: Duration::from_secs(1),
        ..handshake_transport_config()
    };
    let dialer = local_peer_with_config(dialer_secret, [], config).await;
    let mut listener = local_peer_with_config(listener_secret, [], config).await;
    allow_inbound_only(&listener, &dialer).await;
    connect_test_routes(&dialer, &listener).await;
    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::Connected).await;
    let attempts_while_connected = dialer.transport.dial_attempt_count();

    // Keep an exchange on the old primary while the user reconnects. A
    // replacement must not disable stall detection for the original stream.
    dialer.transport.set_force_path_stall(true);
    let pending = dialer
        .client
        .send_text(listener_id.clone(), grant(), "before reconnect")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while dialer.transport.delivery_connection_ids().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first delivery started");
    dialer
        .client
        .request_dial(&listener_id, grant())
        .await
        .unwrap();
    wait_for_dial_attempts(&dialer, attempts_while_connected + 1).await;
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::Connected).await;
    assert!(matches!(
        pending.wait().await,
        Err(DeliveryError::PathStalled)
    ));
    dialer.transport.set_force_path_stall(false);
    assert_eq!(
        dialer.transport.dial_attempt_count(),
        attempts_while_connected + 1
    );

    let handle = dialer
        .client
        .send_text(listener_id.clone(), grant(), "after explicit reconnect")
        .await
        .unwrap();
    let incoming = tokio::time::timeout(Duration::from_secs(5), listener.incoming.recv())
        .await
        .expect("the replacement connection must deliver")
        .unwrap();
    assert_eq!(incoming.body, "after explicit reconnect");
    handle.wait().await.unwrap();
    let connections = dialer.transport.delivery_connection_ids();
    assert_eq!(connections.len(), 2);
    assert_ne!(connections[0], connections[1]);

    dialer.transport.shutdown().await.unwrap();
    listener.transport.shutdown().await.unwrap();
}

/// The non-preferred dial may reach the peer only after both clients already
/// established the preferred connection. Closing opposite halves at grace
/// expiry must not disconnect either client, even while the pair is idle.
#[tokio::test]
async fn delayed_dial_and_peer_redial_agree_after_inbound_grace() {
    let (a, b) = order_dialer_first(
        SecretKey::from_bytes(&[163; 32]),
        SecretKey::from_bytes(&[164; 32]),
    );
    let config = ChatTransportConfig {
        path_mode: IrohPathMode::DirectOnly,
        candidate_grace: Duration::from_millis(150),
        ..handshake_transport_config()
    };
    let mut alice = local_peer_with_config(a, [], config).await;
    let mut bob = local_peer_with_config(b, [], config).await;
    connect_test_routes(&alice, &bob).await;
    let routes = bob.transport.inner().test_routes.lock().await;
    bob.transport
        .replace_contacts([(alice.peer_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_dial_attempts(&bob, 1).await;
    alice
        .transport
        .replace_contacts([(bob.peer_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    wait_for_connection_event(
        &mut bob.connection_events,
        &alice.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    drop(routes);
    wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    tokio::time::sleep(config.candidate_grace * 2).await;
    for peer in [&mut alice, &mut bob] {
        while let Ok(event) = peer.connection_events.try_recv() {
            assert_eq!(event.state, ContactConnectionState::Connected);
        }
        assert_eq!(peer.transport.dial_attempt_count(), 1);
    }
    let delivery = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "after grace")
        .await
        .unwrap();
    delivery.wait().await.unwrap();
    assert_eq!(alice.incoming.recv().await.unwrap().body, "after grace");
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// The lower ID controls its outgoing connection directly so each test
/// can choose which half of the simultaneous pair it closes.
async fn overlapping_dials() -> (TestPeer, TestPeer, iroh::endpoint::Connection) {
    let (a, b) = order_dialer_first(
        SecretKey::from_bytes(&[165; 32]),
        SecretKey::from_bytes(&[166; 32]),
    );
    let config = ChatTransportConfig {
        path_mode: IrohPathMode::DirectOnly,
        candidate_grace: Duration::from_millis(150),
        retry: deferred_retry_config().retry,
        ..handshake_transport_config()
    };
    let alice = local_peer_with_config(a, [], config).await;
    let mut bob = local_peer_with_config(b, [], config).await;
    connect_test_routes(&alice, &bob).await;
    allow_inbound_only(&alice, &bob).await;
    let inner = bob.transport.inner().clone();
    let routes = inner.test_routes.lock().await;
    let preferred = attach_inbound_during_dial(&mut bob, &alice).await;
    drop(routes);
    wait_for_peer_state(&alice, &bob.peer_id, ContactConnectionState::Connected).await;
    tokio::time::sleep(config.candidate_grace * 2).await;
    assert_eq!(preferred.close_reason(), None);
    assert_eq!(bob.transport.standby_active_count(), 1);
    (alice, bob, preferred)
}

/// The lower ID may observe an overlap even when our own outgoing TLS
/// completes after we have attached its inbound connection.
#[tokio::test]
async fn overlapping_dials_wait_for_the_peer_to_release_the_duplicate() {
    let (alice, mut bob, preferred) = overlapping_dials().await;
    alice.transport.drop_primary_for_test(bob.endpoint_id).await;
    wait_for_standby_release(&bob.transport).await;
    assert_eq!(bob.transport.dial_attempt_count(), 1);
    while let Ok(event) = bob.connection_events.try_recv() {
        assert_eq!(event.state, ContactConnectionState::Connected);
    }
    assert_delivery_on(&bob, &alice, &preferred).await;
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// A lost stream can report its error before the connection monitor reports
/// the same close. Both orders must leave the other connection usable.
#[tokio::test]
async fn closing_primary_during_an_exchange_preserves_the_other_dial() {
    let (mut alice, mut bob, preferred) = overlapping_dials().await;
    let first = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "before close")
        .await
        .unwrap();
    let (_send, mut recv) = tokio::time::timeout(Duration::from_secs(2), preferred.accept_bi())
        .await
        .expect("primary did not receive a stream")
        .unwrap();
    let frame = read_document(&mut recv).await.unwrap();
    assert!(
        matches!(frame.frame, ChatFrame::Text { message_id, .. } if message_id == first.message_id)
    );
    preferred.close(0u32.into(), b"peer selected the other connection");
    assert!(matches!(
        first.wait().await,
        Err(DeliveryError::Transport(_))
    ));
    wait_for_standby_release(&bob.transport).await;
    let next = bob
        .client
        .send_text(alice.peer_id.clone(), grant(), "after close")
        .await
        .unwrap();
    let next_id = next.message_id;
    next.wait().await.unwrap();
    assert_eq!(alice.incoming.try_recv().unwrap().message_id, next_id);
    assert_eq!(bob.transport.dial_attempt_count(), 1);
    while let Ok(event) = bob.connection_events.try_recv() {
        assert_eq!(event.state, ContactConnectionState::Connected);
    }
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// After alternating crashes, the surviving client can have just one
/// preferred outbound connection. A later inbound handshake must supersede
/// it even if the old transport still reports a selected path.
#[tokio::test]
async fn later_inbound_dial_supersedes_a_preferred_outbound_without_disconnecting() {
    let (a, b) = order_dialer_first(
        SecretKey::from_bytes(&[161; 32]),
        SecretKey::from_bytes(&[162; 32]),
    );
    let mut alice = local_peer(a, []).await;
    let bob = local_peer(b, []).await;
    allow_inbound_only(&bob, &alice).await;
    connect_test_routes(&alice, &bob).await;
    alice
        .transport
        .replace_contacts([(bob.peer_id.clone(), grant())])
        .await
        .unwrap();
    let initial = wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    let fresh = bob
        .transport
        .endpoint()
        .connect(direct_loopback_addr(&alice.transport).await, CHAT_ALPN)
        .await
        .unwrap();
    let refreshed = wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    assert_eq!(initial.connected_since, refreshed.connected_since);
    assert_delivery_on(&alice, &bob, &fresh).await;
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn automatic_start_preserves_an_inbound_first_connection() {
    let alice = local_peer(SecretKey::from_bytes(&[163; 32]), []).await;
    let bob = local_peer(SecretKey::from_bytes(&[164; 32]), []).await;
    allow_inbound_only(&alice, &bob).await;
    let inbound = bob
        .transport
        .endpoint()
        .connect(direct_loopback_addr(&alice.transport).await, CHAT_ALPN)
        .await
        .unwrap();
    wait_for_peer_state(&alice, &bob.peer_id, ContactConnectionState::Connected).await;
    alice
        .transport
        .inner()
        .ensure_outbound_session(bob.endpoint_id, grant())
        .await;
    assert_delivery_on(&alice, &bob, &inbound).await;
    assert_eq!(alice.transport.dial_attempt_count(), 0);
    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

async fn assert_delivery_on(
    sender: &TestPeer,
    receiver: &TestPeer,
    connection: &iroh::endpoint::Connection,
) {
    let delivery = sender
        .client
        .send_text(
            receiver.peer_id.clone(),
            grant(),
            "after connection selection",
        )
        .await
        .unwrap();
    let (mut send, mut recv) = tokio::time::timeout(Duration::from_secs(1), connection.accept_bi())
        .await
        .expect("first text must use the selected connection")
        .unwrap();
    let request = read_document(&mut recv).await.unwrap();
    assert!(
        matches!(request.frame, ChatFrame::Text {message_id, ..} if message_id == delivery.message_id)
    );
    write_document(
        &mut send,
        &WireEnvelope::new(ChatFrame::accepted(delivery.message_id, 1)),
    )
    .await
    .unwrap();
    send.finish().unwrap();
    delivery.wait().await.unwrap();
}

/// The remote can start a stream before learning which connection won the
/// tie-break. In direct-only mode the loser accepts this stream during grace,
/// then closes without ever becoming a promotable standby.
#[tokio::test]
async fn direct_only_superseded_connection_accepts_first_text_then_expires() {
    let config = ChatTransportConfig {
        path_mode: IrohPathMode::DirectOnly,
        candidate_grace: Duration::from_secs(1),
        ..handshake_transport_config()
    };
    let alice_secret = SecretKey::from_bytes(&[123; 32]);
    let bob_secret = SecretKey::from_bytes(&[124; 32]);
    let bob_id = peer_id_from_secret(&bob_secret);

    let mut alice = local_peer_with_config(alice_secret, [], config).await;
    let bob = local_peer_with_config(bob_secret, [], config).await;
    allow_inbound_only(&alice, &bob).await;
    let addr = direct_loopback_addr(&alice.transport).await;
    let sender = bob.transport.endpoint();
    let first = sender.connect(addr.clone(), CHAT_ALPN).await.unwrap();
    let initial = wait_for_connection_event(
        &mut alice.connection_events,
        &bob_id,
        ContactConnectionState::Connected,
    )
    .await;
    let replacement = sender.connect(addr, CHAT_ALPN).await.unwrap();
    let refreshed = wait_for_connection_event(
        &mut alice.connection_events,
        &bob_id,
        ContactConnectionState::Connected,
    )
    .await;
    assert_eq!(initial.connected_since, refreshed.connected_since);
    let message_id = MessageId::new([125; 16]);
    let (mut send, mut recv) = first.open_bi().await.unwrap();
    write_document(
        &mut send,
        &WireEnvelope::new(ChatFrame::text(message_id, 1, "late first stream").unwrap()),
    )
    .await
    .unwrap();
    send.finish().unwrap();
    let receipt = tokio::time::timeout(Duration::from_secs(2), read_document(&mut recv))
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(receipt.frame, ChatFrame::Accepted { message_id: id, .. } if id == message_id)
    );
    assert_eq!(alice.incoming.try_recv().unwrap().message_id, message_id);
    assert_eq!(alice.transport.standby_connection_count(), 0);
    tokio::time::timeout(Duration::from_secs(3), first.closed())
        .await
        .expect("superseded connection survived grace");
    assert_eq!(replacement.close_reason(), None);

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// A path that stays selected while carrying nothing must fail the delivery in
/// flight, retire its connection, and carry the next message on a new connection.
///
/// The forced-stall seam stands in for the black hole: a loopback delivery
/// completes in microseconds, so without it nothing would ever be in flight when
/// the detector looks.
#[tokio::test]
async fn a_stalled_path_fails_the_delivery_and_reconnects() {
    let config = ChatTransportConfig {
        path_stall_after: Duration::from_millis(150),
        session_health_tick: Duration::from_millis(25),
        ..retry_config()
    };
    let (dialer_secret, listener_secret) = order_dialer_first(
        SecretKey::from_bytes(&[133; 32]),
        SecretKey::from_bytes(&[134; 32]),
    );
    let listener_id = peer_id_from_secret(&listener_secret);

    let dialer = local_peer_with_config(dialer_secret, [], config).await;
    let mut listener = local_peer_with_config(listener_secret, [], config).await;
    allow_inbound_only(&listener, &dialer).await;
    connect_test_routes(&dialer, &listener).await;
    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::Connected).await;

    dialer.transport.set_force_path_stall(true);
    let stalled = dialer
        .client
        .send_text(listener_id.clone(), grant(), "into a black hole")
        .await
        .unwrap();
    // The second message is admitted while the first is in flight, so it waits in
    // the queue across the retirement. It must be delivered on the replacement
    // connection rather than failed for the momentary absence of a primary.
    let queued = dialer
        .client
        .send_text(listener_id.clone(), grant(), "queued across the retirement")
        .await
        .unwrap();
    let result = stalled.wait().await;
    assert!(
        matches!(result, Err(DeliveryError::PathStalled)),
        "a stalled path must fail the delivery, got {result:?}"
    );
    wait_for_path_stall_retirements(&dialer.transport, 1).await;
    assert_eq!(dialer.transport.path_stall_retirement_count(), 1);

    // Recovery is the immediate reconnect path: there is nothing to re-send, so
    // the queued message is delivered once a primary attaches again, and it must
    // not ride the retired connection.
    dialer.transport.set_force_path_stall(false);
    let incoming = tokio::time::timeout(Duration::from_secs(5), listener.incoming.recv())
        .await
        .expect("the replacement connection must deliver the queued message")
        .unwrap();
    assert_eq!(incoming.message_id, queued.message_id);
    assert_eq!(incoming.body, "queued across the retirement");
    queued.wait().await.unwrap();

    let connections = dialer.transport.delivery_connection_ids();
    assert_eq!(
        connections.len(),
        2,
        "the queued message must start on a new connection: {connections:?}"
    );
    assert_ne!(
        connections[0], connections[1],
        "the retired connection must not carry the next message"
    );

    dialer.transport.shutdown().await.unwrap();
    listener.transport.shutdown().await.unwrap();
}

/// A healthy path that carries acknowledgements must never be declared stalled:
/// the detector may only fire on measured evidence, so a session that keeps
/// delivering never retires a connection through it and never logs
/// `session_path_stalled` (which is emitted by the same retirement routine as the
/// recorded count).
#[tokio::test]
async fn a_healthy_session_never_stalls_its_path() {
    let config = ChatTransportConfig {
        // Short enough that health ticks fall inside a delivery, so the healthy
        // arm of the predicate is evaluated rather than merely skipped.
        path_stall_after: Duration::from_millis(10),
        session_health_tick: Duration::from_millis(2),
        ..handshake_transport_config()
    };
    let alice_secret = SecretKey::from_bytes(&[135; 32]);
    let bob_secret = SecretKey::from_bytes(&[136; 32]);
    let alice_id = peer_id_from_secret(&alice_secret);
    let bob_id = peer_id_from_secret(&bob_secret);

    let mut alice = local_peer_with_config(alice_secret, [], config).await;
    let mut bob = local_peer_with_config(bob_secret, [alice_id.clone()], config).await;
    connect_test_routes(&alice, &bob).await;
    alice
        .transport
        .replace_contacts([(bob_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&alice, &bob_id, ContactConnectionState::Connected).await;

    for round in 0..3 {
        let body = format!("healthy {round}");
        let handle = alice
            .client
            .send_text(bob_id.clone(), grant(), body.clone())
            .await
            .unwrap();
        let incoming = tokio::time::timeout(Duration::from_secs(5), bob.incoming.recv())
            .await
            .expect("a healthy path must deliver")
            .unwrap();
        assert_eq!(incoming.body, body);
        handle.wait().await.unwrap();
    }

    assert_eq!(
        alice.transport.path_stall_retirement_count(),
        0,
        "a healthy path must never be declared stalled"
    );
    let connections = alice.transport.delivery_connection_ids();
    assert_eq!(connections.len(), 3, "{connections:?}");

    // A retirement publishes `Not connected`, so its absence is the direct proof
    // that no connection was retired — the detector is the only code that can
    // produce a stall verdict, and it always follows that publication.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
    while let Ok(Some(event)) =
        tokio::time::timeout_at(deadline, alice.connection_events.recv()).await
    {
        assert_ne!(
            event.state,
            ContactConnectionState::NotConnected,
            "a healthy session must not retire its connection"
        );
    }
    assert_eq!(
        alice.client.connection_state(&bob_id, grant()).await,
        Some(ContactConnectionState::Connected)
    );
    assert_eq!(alice.transport.path_stall_retirement_count(), 0);

    alice.transport.shutdown().await.unwrap();
    bob.transport.shutdown().await.unwrap();
}

/// Recovery must stop once the session is shut down.
#[tokio::test]
async fn retry_stops_on_shutdown() {
    let dialer_secret = SecretKey::from_bytes(&[99; 32]);
    let listener_secret = SecretKey::from_bytes(&[100; 32]);
    let listener_id = peer_id_from_secret(&listener_secret);
    let listener_endpoint_id = listener_secret.public();

    let dialer = local_peer_with_config(dialer_secret, [], retry_config()).await;
    set_test_route(
        dialer.transport.inner(),
        listener_endpoint_id,
        unreachable_addr(listener_endpoint_id).await,
    )
    .await;
    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_dial_attempts(&dialer, 2).await;

    // The attempt counter lives in shared transport state, so it stays
    // observable after the transport handle is consumed by shutdown.
    let inner = dialer.transport.inner().clone();
    dialer.transport.shutdown().await.unwrap();
    let attempts_after_shutdown = inner.dial_attempts.load(Ordering::Acquire);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        inner.dial_attempts.load(Ordering::Acquire),
        attempts_after_shutdown,
        "a shut-down session must not schedule further dials"
    );
}

/// A failed worker must not leave the endpoint and its sessions running
/// after the caller has moved to the replacement transport.
#[tokio::test]
async fn shutdown_cleans_up_after_worker_failure() {
    let contact = peer_id_from_secret(&SecretKey::from_bytes(&[218; 32]));
    let mut peer = local_peer(SecretKey::from_bytes(&[217; 32]), [contact.clone()]).await;
    let endpoint = peer.transport.endpoint().clone();
    peer.transport.accept_task.abort();
    let worker = tokio::spawn(async { panic!("injected accept failure") });
    while !worker.is_finished() {
        tokio::task::yield_now().await;
    }
    peer.transport.accept_task = worker;
    let error = peer.transport.shutdown().await.unwrap_err();
    assert!(matches!(error, super::ChatStartError::Shutdown(_)));
    assert!(endpoint.is_closed());
    assert_eq!(peer.client.connection_state(&contact, grant()).await, None);
}

/// Recovery must stop once the contact is removed from the local allowlist.
#[tokio::test]
async fn retry_stops_when_contact_is_removed() {
    let dialer_secret = SecretKey::from_bytes(&[101; 32]);
    let listener_secret = SecretKey::from_bytes(&[102; 32]);
    let listener_id = peer_id_from_secret(&listener_secret);
    let listener_endpoint_id = listener_secret.public();

    let dialer = local_peer_with_config(dialer_secret, [], retry_config()).await;
    set_test_route(
        dialer.transport.inner(),
        listener_endpoint_id,
        unreachable_addr(listener_endpoint_id).await,
    )
    .await;
    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_dial_attempts(&dialer, 2).await;

    let inner = dialer.transport.inner().clone();
    dialer.transport.replace_contacts([]).await.unwrap();
    assert_eq!(
        dialer.client.connection_state(&listener_id, grant()).await,
        None
    );
    let attempts_after_removal = inner.dial_attempts.load(Ordering::Acquire);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        inner.dial_attempts.load(Ordering::Acquire),
        attempts_after_removal,
        "a removed contact must not be dialed again"
    );

    dialer.transport.shutdown().await.unwrap();
}

/// An explicit reconnect request must attempt immediately, not wait out backoff.
#[tokio::test]
async fn explicit_reconnect_attempts_without_waiting_for_backoff() {
    let dialer_secret = SecretKey::from_bytes(&[103; 32]);
    let listener_secret = SecretKey::from_bytes(&[104; 32]);
    let listener_id = peer_id_from_secret(&listener_secret);
    let listener_endpoint_id = listener_secret.public();

    let dialer = local_peer_with_config(dialer_secret, [], deferred_retry_config()).await;
    set_test_route(
        dialer.transport.inner(),
        listener_endpoint_id,
        unreachable_addr(listener_endpoint_id).await,
    )
    .await;
    dialer
        .transport
        .replace_contacts([(listener_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_peer_state(&dialer, &listener_id, ContactConnectionState::NotConnected).await;
    assert_eq!(dialer.transport.dial_attempt_count(), 1);

    dialer
        .client
        .request_dial(&listener_id, grant())
        .await
        .unwrap();
    wait_for_dial_attempts(&dialer, 2).await;

    // An unknown contact cannot be reconnected explicitly.
    let unknown = PeerId::from_canonical(SecretKey::from_bytes(&[105; 32]).public().to_string());
    assert!(matches!(
        dialer.client.request_dial(&unknown, grant()).await,
        Err(DeliveryError::NotAContact)
    ));

    dialer.transport.shutdown().await.unwrap();
}

/// Rebuilding the transport for a new configuration must keep the peer identity.
///
/// A runtime transport-mode or relay change rebuilds the endpoint, so it relies
/// on the same device secret producing the same `EndpointId`. Otherwise every
/// stored contact would become invalid after a mode switch.
#[tokio::test]
async fn rebuilding_with_the_same_secret_preserves_the_peer_identity() {
    let secret = SecretKey::from_bytes(&[121; 32]);
    let peer_id = peer_id_from_secret(&secret);
    let endpoint_id = secret.public();

    let first = local_peer_with_config(secret.clone(), [], retry_config()).await;
    assert_eq!(first.peer_id, peer_id);
    assert_eq!(first.transport.endpoint().id(), endpoint_id);
    first.transport.shutdown().await.unwrap();

    // A second endpoint bound from the same secret reports the same identity and
    // therefore accepts the same stored contacts.
    let second = local_peer_with_config(secret, [], retry_config()).await;
    assert_eq!(second.peer_id, peer_id);
    assert_eq!(second.transport.endpoint().id(), endpoint_id);
    second.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn outbound_dials_are_bounded_by_shared_semaphore() {
    use crate::network::identity::peer_id_to_endpoint_id;

    let alice_secret = SecretKey::from_bytes(&[99; 32]);
    let alice = local_peer_with_config(alice_secret, [], ChatTransportConfig::default()).await;
    let contact_count = MAX_OUTBOUND_DIALS + 4;
    let mut contacts = Vec::with_capacity(contact_count);
    for index in 0..contact_count {
        let mut bytes = [110_u8; 32];
        bytes[0] = index as u8;
        let peer = peer_id_from_secret(&SecretKey::from_bytes(&bytes));
        let endpoint_id = peer_id_to_endpoint_id(&peer).unwrap();
        let id = i64::try_from(index).unwrap() + 1;
        contacts.push((peer, permission(id, id)));
        let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead_listener.local_addr().unwrap();
        drop(dead_listener);
        set_test_route(
            alice.transport.inner(),
            endpoint_id,
            EndpointAddr::from_parts(endpoint_id, vec![TransportAddr::Ip(dead_addr)]),
        )
        .await;
    }

    alice
        .transport
        .replace_contacts(contacts.clone())
        .await
        .unwrap();
    for (peer, grant) in &contacts {
        tokio::time::timeout(Duration::from_secs(5), async {
            while alice.client.connection_state(peer, *grant).await
                != Some(ContactConnectionState::NotConnected)
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    assert!(alice.transport.dial_peak_occupancy() <= MAX_OUTBOUND_DIALS);
    assert_eq!(alice.transport.dial_attempt_count(), contact_count);

    alice.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn inbound_session_budget_rejects_extra_connections() {
    let intruder_secret = SecretKey::from_bytes(&[96; 32]);
    let intruder_id = peer_id_from_secret(&intruder_secret);
    let alice = local_peer(SecretKey::from_bytes(&[95; 32]), [intruder_id]).await;
    alice
        .transport
        .drop_session_for_test(intruder_secret.public())
        .await;
    let alice_addr = direct_loopback_addr(&alice.transport).await;
    let _budget = exhaust_inbound_session_budget(alice.transport.inner()).await;
    assert_eq!(inbound_session_budget(alice.transport.inner()), 0);

    let intruder = raw_endpoint(intruder_secret).await;

    let connection = intruder.connect(alice_addr, CHAT_ALPN).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        connection.open_bi().await.is_err(),
        "server should close connections when the inbound session budget is exhausted"
    );

    alice.transport.shutdown().await.unwrap();
    intruder.close().await;
}

#[tokio::test]
async fn inbound_handler_budget_rejects_connections_before_handshake() {
    let alice = local_peer(SecretKey::from_bytes(&[97; 32]), []).await;
    let alice_addr = direct_loopback_addr(&alice.transport).await;
    let _budget = exhaust_inbound_handler_budget(alice.transport.inner()).await;
    assert_eq!(inbound_handler_budget(alice.transport.inner()), 0);

    let intruder = raw_endpoint(SecretKey::from_bytes(&[98; 32])).await;

    let result = tokio::time::timeout(
        Duration::from_secs(2),
        intruder.connect(alice_addr, CHAT_ALPN),
    )
    .await
    .expect("connection refusal should not hang")
    .map(|_| ())
    .is_err();
    assert!(
        result,
        "server should refuse connections when the inbound handler budget is exhausted"
    );

    alice.transport.shutdown().await.unwrap();
    intruder.close().await;
}

#[tokio::test]
async fn removing_contact_releases_pending_dial_permit_before_returning() {
    let alice = local_peer(SecretKey::from_bytes(&[151; 32]), []).await;
    let remote = peer_id_from_secret(&SecretKey::from_bytes(&[152; 32]));
    let inner = alice.transport.inner().clone();
    // Hold the dial after admission, independent of QUIC timeout timing.
    let routes = inner.test_routes.lock().await;
    alice
        .transport
        .replace_contacts([(remote, grant())])
        .await
        .unwrap();
    wait_for_dial_attempts(&alice, 1).await;
    assert_eq!(
        inner.outbound_dials.available_permits(),
        MAX_OUTBOUND_DIALS - 1
    );
    alice.transport.replace_contacts([]).await.unwrap();
    assert_eq!(inner.outbound_dials.available_permits(), MAX_OUTBOUND_DIALS);
    drop(routes);
    alice.transport.shutdown().await.unwrap();
}

async fn attach_inbound_during_dial(
    alice: &mut TestPeer,
    bob: &TestPeer,
) -> iroh::endpoint::Connection {
    alice
        .transport
        .replace_contacts([(bob.peer_id.clone(), grant())])
        .await
        .unwrap();
    wait_for_dial_attempts(alice, 1).await;
    let inbound = bob
        .transport
        .endpoint()
        .connect(direct_loopback_addr(&alice.transport).await, CHAT_ALPN)
        .await
        .unwrap();
    wait_for_connection_event(
        &mut alice.connection_events,
        &bob.peer_id,
        ContactConnectionState::Connected,
    )
    .await;
    inbound
}

#[tokio::test]
async fn inbound_primary_preserves_pending_dial_across_manual_reconnect() {
    let mut alice = local_peer(SecretKey::from_bytes(&[153; 32]), []).await;
    let bob = local_peer(SecretKey::from_bytes(&[154; 32]), []).await;
    let inner = alice.transport.inner().clone();
    let routes = inner.test_routes.lock().await;
    let _inbound = attach_inbound_during_dial(&mut alice, &bob).await;
    assert_eq!(
        inner.outbound_dials.available_permits(),
        MAX_OUTBOUND_DIALS - 1
    );
    alice
        .client
        .request_dial(&bob.peer_id, grant())
        .await
        .unwrap();
    wait_for_peer_state(&alice, &bob.peer_id, ContactConnectionState::Connecting).await;
    assert_eq!(alice.transport.dial_attempt_count(), 1);
    alice.transport.shutdown().await.unwrap();
    assert_eq!(inner.outbound_dials.available_permits(), MAX_OUTBOUND_DIALS);
    drop(routes);
    bob.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn late_dial_error_does_not_pollute_connected_diagnostics() {
    let mut alice = local_peer(SecretKey::from_bytes(&[155; 32]), []).await;
    let bob = local_peer(SecretKey::from_bytes(&[156; 32]), []).await;
    let inner = alice.transport.inner().clone();
    let mut routes = inner.test_routes.lock().await;
    // Iroh rejects a dial to self as soon as the route lookup completes.
    routes.insert(bob.endpoint_id, EndpointAddr::new(alice.endpoint_id));
    let _inbound = attach_inbound_during_dial(&mut alice, &bob).await;
    drop(routes);
    let _released = tokio::time::timeout(
        Duration::from_secs(2),
        inner
            .outbound_dials
            .acquire_many(MAX_OUTBOUND_DIALS.try_into().unwrap()),
    )
    .await
    .expect("dial did not finish")
    .unwrap();
    assert_eq!(
        alice.client.connection_state(&bob.peer_id, grant()).await,
        Some(ContactConnectionState::Connected)
    );
    alice.transport.shutdown().await.unwrap();
    while let Ok(event) = alice.connection_events.try_recv() {
        assert_eq!(event.state, ContactConnectionState::Connected);
        assert_eq!(event.dial_failures, 0);
        assert!(event.last_dial_error.is_none());
        assert!(event.next_dial_at.is_none());
    }
    bob.transport.shutdown().await.unwrap();
}
