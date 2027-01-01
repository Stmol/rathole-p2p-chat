use super::*;
use crate::{
    invitation::test_roster,
    network::identity::restore_secret,
    storage::{account, sqlite::Repository},
};

#[tokio::test]
async fn retired_events_keep_the_original_conversation_through_ownership_changes() {
    for restore_a in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let lock = ProfileLock::acquire(home.path()).unwrap();
        let (identity, mut db) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
        let alice = restore_secret(identity.device.as_ref()).unwrap();
        let bob = SecretKey::generate();
        let peer = peer_id_from_secret(&bob);
        let owner_a = nostr::key::Keys::generate();
        let owner_b = nostr::key::Keys::generate();
        let now = nostr::types::Timestamp::now().as_secs();
        let initial = db
            .accept(test_roster(&owner_a, &[&bob], &[], now - 1), |_, _| Ok(()))
            .unwrap();
        let original = initial.owner(&peer).unwrap();
        let mut pair = connect_pair(alice, bob.clone(), original).await;
        pair.alice.contacts = Contacts::from_snapshot(&initial);
        pair.alice.send_text(original.contact, "out".into()).await;
        let settlement = pair.alice.completions.join_next().await.unwrap().unwrap();
        assert_eq!(settlement.delivery, DeliveryState::Delivered);
        let receipt = pair
            .bob_client
            .send_text(peer_id_from_secret(&pair.alice.secret_key), grant(), "in")
            .await
            .unwrap()
            .wait()
            .await
            .unwrap();
        let incoming = pair.alice.incoming_rx.recv().await.unwrap();
        let status = loop {
            let event = pair.alice.connection_events_rx.recv().await.unwrap();
            if event.state.is_connected() {
                break event;
            }
        };
        let mut active = original;
        let mut owners = vec![&owner_b];
        if restore_a {
            owners.push(&owner_a);
        }
        for owner in owners {
            let (snapshot, cleanup) = pair
                .alice
                .transport
                .edit_contacts(|| {
                    let before = db.load().unwrap();
                    db.apply(&before, ContactEdit::RemoveContact(active.contact))
                        .unwrap();
                    let after = db
                        .accept(test_roster(owner, &[&bob], &[], now), |_, _| Ok(()))
                        .unwrap();
                    let projection = Contacts::from_snapshot(&after);
                    let peers = projection.peers();
                    (projection, peers)
                })
                .await
                .unwrap();
            cleanup.unwrap();
            pair.alice.contacts.replace(snapshot);
            active = pair.alice.contacts.owner(&peer).unwrap();
            assert_ne!(active.id, original.id);
        }
        assert_eq!(active.contact == original.contact, restore_a);
        let before = pair.alice.contacts.clone();
        let sent_id = settlement.message_id;
        pair.alice.publish_incoming(incoming);
        pair.alice.handle_connection_event(status);
        pair.alice.settle(settlement);
        let commands = pair.commands.try_iter().collect::<Vec<_>>();
        assert!(matches!(commands.as_slice(),[
            UiCommand::OutgoingQueued{contact_id:queued,message_id:sent,..},
            UiCommand::IncomingMessage{contact_id:received,message_id,body,..},
            UiCommand::OutgoingSettled{contact_id:settled,message_id:completed,delivery:DeliveryState::Delivered}
        ] if [*queued,*received,*settled]==[original.contact;3] && *sent==sent_id && *completed==sent_id && *message_id==receipt.message_id && body=="in"));
        for action in [
            UiEffect::RetryContact(original),
            UiEffect::RemoveDevice(original),
        ] {
            pair.alice.handle_effect(action).await.unwrap();
            assert!(
                matches!(pair.commands.try_recv(),Ok(UiCommand::ContactStatus(id, message)) if id == original.contact && message=="Device permission changed")
            );
        }
        assert_eq!(pair.alice.contacts, before);
        pair.alice.transport.shutdown().await.unwrap();
        pair.bob.shutdown().await.unwrap();
    }
}
async fn remote_device(
    alice: &ChatTransport,
    key: SecretKey,
) -> (ChatTransport, mpsc::Receiver<IncomingText>) {
    let (transport, _, incoming, _) = ChatTransport::start_with_config(
        key,
        [],
        ChatTransportConfig {
            path_mode: IrohPathMode::DirectOnly,
            ..Default::default()
        },
        vec![],
    )
    .await
    .unwrap();
    connect_routes(alice, &transport).await;
    (transport, incoming)
}

async fn approve_alice(db: &mut Repository, transport: &ChatTransport, alice: &PeerId) {
    let initial = db.load().unwrap();
    let snapshot = db.apply(&initial, ContactEdit::Add(alice.clone())).unwrap();
    transport
        .replace_contacts(Contacts::from_snapshot(&snapshot).peers())
        .await
        .unwrap();
}

async fn await_states(alice: &mut SessionRuntime<ContactBook>, states: &[(&PeerId, Grant, bool)]) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let mut ready = true;
            for &(peer, grant, wanted) in states {
                let state = alice.client.connection_state(peer, grant).await.unwrap();
                ready &= state.is_connected() == wanted;
            }
            if ready {
                return;
            }
            let event = alice.connection_events_rx.recv().await.unwrap();
            alice.handle_connection_event(event);
        }
    })
    .await
    .expect("connection state did not converge");
    while let Ok(event) = alice.connection_events_rx.try_recv() {
        alice.handle_connection_event(event);
    }
}

async fn manual_send(
    alice: &mut SessionRuntime<ContactBook>,
    target: &PeerId,
    body: &str,
    expected: DeliveryState,
) {
    let grant = alice.contacts.owner(target).unwrap();
    let attempts = alice.transport.submission_attempt_count();
    alice.send_text(grant.contact, body.into()).await;
    assert_eq!(alice.transport.submission_attempt_count(), attempts + 1);
    assert_eq!(alice.completions.len(), 1);
    let result = tokio::time::timeout(Duration::from_secs(10), alice.completions.join_next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!((&result.peer, result.grant), (target, grant));
    assert_eq!(result.delivery, expected);
    alice.settle(result);
}

#[tokio::test]
async fn asymmetric_approval_requires_separate_manual_submissions() {
    three_profiles(true).await;
}

#[tokio::test]
async fn repeated_rejections_rotate_between_connected_devices() {
    three_profiles(false).await;
}

async fn three_profiles(secondary_approves: bool) {
    let homes = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let [alice_lock, primary_lock, secondary_lock] = homes
        .each_ref()
        .map(|home| ProfileLock::acquire(home.path()).unwrap());
    let profile = StorageProfile::DevFile;
    let (identity, mut db) = account::bootstrap(profile, &alice_lock).unwrap();
    let alice_key = restore_secret(identity.device.as_ref()).unwrap();
    let alice_peer = peer_id_from_secret(&alice_key);
    let (owner, mut primary_db) = account::bootstrap(profile, &primary_lock).unwrap();
    let primary_key = restore_secret(owner.device.as_ref()).unwrap();
    let primary = peer_id_from_secret(&primary_key);
    let (device, _) = account::bootstrap(profile, &secondary_lock).unwrap();
    let secondary_key = restore_secret(device.device.as_ref()).unwrap();
    let (secondary, _) = account::request(profile, &secondary_lock, owner.account_id).unwrap();
    let now = nostr::types::Timestamp::now();
    let event = test_roster(
        owner.authority.signer().unwrap(),
        &[&primary_key, &secondary_key],
        &[],
        now.as_secs(),
    )
    .into_verified(now)
    .unwrap();
    let local = primary_db.load().unwrap().local;
    primary_db.save_roster(&local, &event).unwrap();
    account::link(
        profile,
        &secondary_lock,
        event.clone().confirm(owner.account_id, now).unwrap(),
    )
    .unwrap();
    let (_, mut secondary_db) = account::bootstrap(profile, &secondary_lock).unwrap();
    let snapshot = db
        .accept(event.confirm(owner.account_id, now).unwrap(), |_, _| Ok(()))
        .unwrap();
    let first = snapshot.owner(&primary).unwrap();
    let second = snapshot.owner(&secondary).unwrap();
    assert_eq!(first.contact, second.contact);
    let contacts = Contacts::from_snapshot(&snapshot);
    let book = ContactBook::new(profile, alice_lock.into(), snapshot);
    let startup = startup_with_relays_for_test(alice_key, vec![], book, IrohPathMode::DirectOnly);
    let (_effects, effects) = mpsc::channel(8);
    let (tx, commands) = std::sync::mpsc::channel();
    let (_shutdown, rx) = oneshot::channel();
    let mut alice = startup.bind(effects, tx, rx).await.unwrap();
    let (bob, mut bob_rx) = remote_device(&alice.transport, primary_key).await;
    let (linked, mut linked_rx) = remote_device(&alice.transport, secondary_key.clone()).await;
    if secondary_approves {
        approve_alice(&mut secondary_db, &linked, &alice_peer).await;
    }
    alice
        .transport
        .replace_contacts(contacts.peers())
        .await
        .unwrap();
    alice.contacts = contacts;
    let both = [(&primary, first, true), (&secondary, second, true)];
    await_states(&mut alice, &both).await;
    alice
        .send_text(
            first.contact,
            "x".repeat(crate::protocol::MAX_TEXT_BYTES + 1),
        )
        .await;
    assert_eq!(alice.transport.submission_attempt_count(), 1);
    assert!(alice.completions.is_empty());
    assert!(
        commands.try_iter().any(
            |c| matches!(c,UiCommand::SendRejected{contact_id,message} if contact_id==first.contact && message=="Message is too long")
        )
    );
    for (index, target) in [&primary, &secondary, &primary, &secondary]
        .into_iter()
        .enumerate()
    {
        await_states(&mut alice, &both).await;
        manual_send(&mut alice, target, "manual", DeliveryState::UnknownContact).await;
        assert_eq!(bob.unauthorized_text_count(), index / 2 + 1);
        assert_eq!(linked.unauthorized_text_count(), index.div_ceil(2));
        assert!(bob_rx.try_recv().is_err() && linked_rx.try_recv().is_err());
        let retired = alice.contacts.owner(target).unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = alice.connection_events_rx.recv().await.unwrap();
                let disconnected = event.grant == retired && !event.state.is_connected();
                alice.handle_connection_event(event);
                if disconnected {
                    break;
                }
            }
        })
        .await
        .expect("rejected connection must close");
        if secondary_approves {
            break;
        }
    }
    await_states(&mut alice, &both).await;
    assert_eq!(
        alice.contacts.views()[0].approval_required,
        !secondary_approves
    );
    if secondary_approves {
        manual_send(
            &mut alice,
            &secondary,
            "secondary",
            DeliveryState::Delivered,
        )
        .await;
        assert_eq!(linked_rx.try_recv().unwrap().body, "secondary");
        assert_eq!(bob.unauthorized_text_count(), 1);
        assert!(bob_rx.try_recv().is_err());
    }
    linked.shutdown().await.unwrap();
    assert!(linked_rx.try_recv().is_err());
    if secondary_approves {
        await_states(&mut alice, &[(&secondary, second, false)]).await;
        alice
            .transport
            .drop_primary_for_test(bob.endpoint().id())
            .await;
        await_states(&mut alice, &[(&primary, first, false)]).await;
        approve_alice(&mut primary_db, &bob, &alice_peer).await;
        await_states(&mut alice, &[(&primary, first, true)]).await;
        manual_send(&mut alice, &primary, "primary", DeliveryState::Delivered).await;
        assert_eq!(bob_rx.try_recv().unwrap().body, "primary");
        assert_eq!(bob.unauthorized_text_count(), 1);
        assert!(!alice.contacts.views()[0].approval_required);
        let (reconnected, mut returned) = remote_device(&alice.transport, secondary_key).await;
        let approved = Contacts::from_snapshot(&secondary_db.load().unwrap());
        reconnected
            .replace_contacts(approved.peers())
            .await
            .unwrap();
        await_states(&mut alice, &both).await;
        manual_send(&mut alice, &primary, "both", DeliveryState::Delivered).await;
        assert_eq!(bob_rx.try_recv().unwrap().body, "both");
        reconnected.shutdown().await.unwrap();
        assert!(returned.try_recv().is_err());
    }
    alice.transport.shutdown().await.unwrap();
    bob.shutdown().await.unwrap();
    assert!(bob_rx.try_recv().is_err());
}
