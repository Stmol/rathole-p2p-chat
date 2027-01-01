use super::*;
use crate::{
    application::chat_session::friend::FixtureResolver,
    domain::{
        contact::{ApprovalAction, KeyConfirmation},
        friend::{Address, FriendId, FriendIntent as Intent, FriendUpdate as Update, MaskedInput},
        identity::AccountId,
    },
    invitation::VerifiedInvitation,
    network::chat::IrohPathMode,
    tui::DeliveryState,
};
use nostr::{
    event::{EventBuilder, FinalizeEvent, Kind},
    key::Keys,
};
use serde_json::json;
mod refresh;
mod search;

async fn setup(home: &tempfile::TempDir, account: AccountId) -> (ContactBook, LocalRelay, Relay) {
    let mut book = open(home);
    let (server, relay) = LocalRelay::start(account).await;
    let row = NostrRow::new(relay.as_str(), RelaySource::User, true, false).unwrap();
    book.save_nostr_policy(NostrPolicy::new(1, vec![row]).unwrap())
        .unwrap();
    (book, server, relay)
}

impl Fixture {
    async fn friend(&mut self, intent: Intent) {
        self.session
            .handle_effect(UiEffect::Friend(intent))
            .await
            .unwrap();
    }

    fn result(&self) -> Update {
        self.commands
            .try_iter()
            .find_map(|command| match command {
                UiCommand::Friend(update) => Some(update),
                _ => None,
            })
            .expect("friend response")
    }

    async fn start_search(&mut self, intent: Intent) {
        let id = intent.id();
        self.friend(intent).await;
        assert!(matches!(self.result(), Update::Destinations(request, _) if request == id));
        self.friend(Intent::Search(id, vec![])).await;
    }

    async fn collect(&mut self) {
        let completion = self.session.friend.next().await;
        self.session.complete_friend(completion).unwrap();
    }

    async fn answer(&mut self, relay: &LocalRelay, roster: &VerifiedInvitation) {
        timeout(LIMIT, async {
            tokio::join!(self.collect(), relay.friend(Some(roster.event()), None))
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn review_targets_are_single_use_and_stale_results_never_reopen_them() {
    let home = tempfile::tempdir().unwrap();
    let roster = VerifiedInvitation::issue(
        &Keys::generate(),
        &iroh::SecretKey::generate(),
        Timestamp::now(),
    )
    .unwrap();
    let key = roster.account();
    let (book, server, relay) = setup(&home, key).await;
    let mut app = Fixture::start(book).await;
    let hint = RelayHint::parse("wss://unselected.test").unwrap();
    let text = PublicProfile::selected(key, std::slice::from_ref(&hint))
        .unwrap()
        .encode()
        .unwrap();
    let start = |id| Intent::Preview(FriendId(id), MaskedInput::new(text.clone()));
    app.friend(start(1)).await;
    let Update::Destinations(_, preview) = app.result() else {
        panic!("no preview")
    };
    assert_eq!(preview.hints, [hint]);
    assert_eq!(preview.configured, [relay]);
    assert_eq!(preview.account, Some(key));
    app.friend(Intent::Search(FriendId(1), vec![])).await;
    let (late, ()) = timeout(LIMIT, async {
        tokio::join!(
            app.session.friend.next(),
            server.friend(Some(roster.event()), None)
        )
    })
    .await
    .unwrap();
    app.friend(Intent::Cancel(FriendId(1))).await;
    app.start_search(start(2)).await;
    app.session.complete_friend(late).unwrap();
    assert!(app.commands.try_iter().next().is_none());
    app.answer(&server, &roster).await;
    assert!(matches!(app.result(), Update::Review(FriendId(2), _, _)));
    app.action(Save(RequestId(1), Alias::new("Owner".into()).unwrap()));
    assert!(matches!(app.updates().last(), Some(Saved(_))));
    app.friend(Intent::Confirm(
        FriendId(2),
        ApprovalAction::Add,
        KeyConfirmation::Pinned,
    ))
    .await;
    assert!(matches!(app.result(), Update::Failed(..)));
    assert_eq!(app.session.contacts.len(), 0);
    app.friend(Intent::Confirm(
        FriendId(2),
        ApprovalAction::Add,
        KeyConfirmation::Pinned,
    ))
    .await;
    assert!(
        matches!(app.result(), Update::Failed(_, message, _) if message.contains("no longer active"))
    );
    app.friend(start(3)).await;
    assert!(matches!(app.result(), Update::Destinations(..)));
    app.session
        .repository
        .save_nostr_policy(NostrPolicy::new(1, vec![]).unwrap())
        .unwrap();
    app.friend(Intent::Search(FriendId(3), vec![])).await;
    assert!(matches!(app.result(), Update::Failed(..)));
    assert!(app.view().publication.is_none());
    app.close().await;
}

#[tokio::test]
async fn live_link_retains_pending_delivery_but_retires_independent_permission() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut book, server, _) = setup(&home, key).await;
    let primary = iroh::SecretKey::generate();
    let remote = iroh::SecretKey::generate();
    let peer = peer_id_from_secret(&remote);
    let local = book.current().unwrap().local.peer().clone();
    book.offline(|db, snapshot| db.apply(snapshot, Edit::Add(peer.clone())))
        .unwrap();
    let old = book.owner(&peer).unwrap().unwrap();
    let id = old.contact;
    let mut app = Fixture::start(book).await;
    let (bob, _, mut incoming, _events) = ChatTransport::start_with_config(
        remote.clone(),
        [],
        ChatTransportConfig {
            path_mode: IrohPathMode::DirectOnly,
            ..Default::default()
        },
        vec![],
    )
    .await
    .unwrap();
    connect_routes(&app.session.transport, &bob).await;
    bob.replace_contacts([(local, old)]).await.unwrap();
    let connected = timeout(LIMIT, async {
        loop {
            let event = app.session.connection_events_rx.recv().await.unwrap();
            if event.state.is_connected() {
                break event;
            }
        }
    })
    .await
    .unwrap();
    app.start_search(Intent::Preview(FriendId(1), MaskedInput::new(key.npub())))
        .await;
    let now = Timestamp::now();
    let roster = test_roster(&keys, &[&primary, &remote], &[], now.as_secs() - 1)
        .into_verified(now)
        .unwrap();
    let profile = EventBuilder::new(Kind::Metadata, json!({"display_name":"Боб"}).to_string())
        .finalize(&keys)
        .unwrap();
    timeout(LIMIT, async {
        tokio::join!(
            app.collect(),
            server.friend(Some(roster.event()), Some(&profile))
        )
    })
    .await
    .unwrap();
    let action = ApprovalAction::Link(id);
    assert!(
        matches!(app.result(), Update::Review(_, preview, _) if preview.action == action
        && preview.public_name.as_ref().map(Alias::as_str) == Some("Боб"))
    );
    assert!(
        app.session
            .repository
            .current()
            .unwrap()
            .profiles
            .cached(key)
            .is_none()
    );
    app.session.send_text(id, "once".into()).await;
    let UiCommand::OutgoingQueued { message_id, .. } = app.commands.try_recv().unwrap() else {
        panic!("not admitted")
    };
    assert_eq!(
        timeout(LIMIT, incoming.recv()).await.unwrap().unwrap().body,
        "once"
    );
    app.friend(Intent::Confirm(
        FriendId(1),
        action,
        KeyConfirmation::Pinned,
    ))
    .await;
    assert!(matches!(app.result(), Update::Finished(..)));
    let linked = app.session.contacts.owner(&peer).unwrap();
    assert_eq!(linked.contact, id);
    assert_ne!(linked.id, old.id);
    let views = app.session.contacts.views();
    assert_eq!(views[0].label(), "Боб");
    let device = views[0]
        .devices
        .iter()
        .find(|device| device.grant == linked)
        .unwrap();
    assert_eq!(
        device.role,
        Some(crate::domain::account_profile::ProfileRole::Linked)
    );
    assert_eq!(app.session.client.connection_state(&peer, old).await, None);
    let active = app.session.contacts.clone();
    app.session.handle_connection_event(connected);
    let result = app.session.completions.join_next().await.unwrap().unwrap();
    app.session.settle(result);
    assert_eq!(app.session.contacts, active);
    assert!(
        matches!(app.commands.try_recv(), Ok(UiCommand::OutgoingSettled {contact_id, message_id: settled, delivery: DeliveryState::Delivered | DeliveryState::Unconfirmed}) if contact_id == id && message_id == settled)
    );
    let retained = app.session.contacts.owner(roster.primary()).unwrap();
    let update = test_roster(
        &keys,
        &[&primary],
        std::slice::from_ref(&peer),
        now.as_secs(),
    )
    .into_verified(now)
    .unwrap();
    app.start_search(Intent::Refresh(FriendId(2), id)).await;
    app.answer(&server, &update).await;
    assert!(matches!(app.result(), Update::Review(..)));
    assert_eq!(app.session.contacts.owner(&peer), Some(linked));
    app.friend(Intent::Confirm(
        FriendId(2),
        ApprovalAction::Update(id),
        KeyConfirmation::Pinned,
    ))
    .await;
    assert!(matches!(app.result(), Update::Finished(..)));
    assert_eq!(app.session.contacts.owner(&peer), None);
    assert_eq!(app.session.contacts.owner(roster.primary()), Some(retained));
    assert_eq!(
        app.session.client.connection_state(&peer, linked).await,
        None
    );
    assert!(incoming.try_recv().is_err());
    let owner = app.view().account;
    app.friend(Intent::Copy(FriendId(3), id, owner)).await;
    assert!(matches!(app.result(), Update::Failed(..)));
    app.session.profile.fail_copy = true;
    app.friend(Intent::Copy(FriendId(4), id, key)).await;
    assert!(matches!(app.result(), Update::Failed(..)));
    assert!(app.session.profile.clipboard.is_empty());
    app.session.profile.fail_copy = false;
    app.friend(Intent::Copy(FriendId(5), id, key)).await;
    assert!(matches!(app.result(), Update::Finished(..)));
    assert_eq!(app.session.profile.clipboard, [key.npub()]);
    app.close().await;
    bob.shutdown().await.unwrap();
    assert_eq!(open(&home).owner(&peer).unwrap(), None);
}

#[tokio::test]
async fn named_approval_loses_its_badge_on_restart_or_outage_and_never_follows_reassignment() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let roster =
        VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), Timestamp::now()).unwrap();
    let key = roster.account();
    let (book, server, _) = setup(&home, key).await;
    let name = "amy@example.test";
    let profile = EventBuilder::new(
        Kind::Metadata,
        json!({"nip05":name, "name":"amy"}).to_string(),
    )
    .custom_created_at(Timestamp::from_secs(100))
    .finalize(&keys)
    .unwrap();
    let serve = || server.friend(Some(roster.event()), Some(&profile));
    let mut app = Fixture::start(book).await;
    app.session.friend.resolver = Some(FixtureResolver::Mapping(key));
    app.start_search(Intent::Preview(FriendId(1), MaskedInput::new(name.into())))
        .await;
    timeout(LIMIT, async { tokio::join!(app.collect(), serve()) })
        .await
        .unwrap();
    assert!(
        matches!(app.result(), Update::Review(_, review, _) if review.name.as_deref() == Some(name))
    );
    app.friend(Intent::Confirm(
        FriendId(1),
        ApprovalAction::Add,
        KeyConfirmation::Compared(key),
    ))
    .await;
    assert!(matches!(app.result(), Update::Finished(..)));
    let grant = app.session.contacts.owner(roster.primary()).unwrap();
    let verified = Some(Address::Verified(name.into()));
    let unavailable = Some(Address::Unavailable(name.into()));
    assert_eq!(app.session.contacts.views()[0].address, verified);
    assert_eq!(app.session.contacts.views()[0].label(), "amy");
    for (request, body, expected) in [
        (
            2,
            json!({"name":"A","display_name":"Renamed"}),
            Some("Renamed"),
        ),
        (3, json!({}), None),
        (
            4,
            json!({"nip05":name,"name":"Amy again"}),
            Some("Amy again"),
        ),
    ] {
        let next = EventBuilder::new(Kind::Metadata, body.to_string())
            .custom_created_at(Timestamp::from_secs(100 + request))
            .finalize(&keys)
            .unwrap();
        app.start_search(Intent::Refresh(FriendId(request), grant.contact))
            .await;
        timeout(LIMIT, async {
            tokio::join!(
                app.collect(),
                server.friend(Some(roster.event()), Some(&next))
            )
        })
        .await
        .unwrap();
        assert!(
            matches!(app.result(), Update::ContactResult(_, target, _, _) if target == grant.contact)
        );
        let rows = app.session.contacts.views();
        assert_eq!(rows[0].public_name.as_ref().map(Alias::as_str), expected);
        assert_eq!(rows[0].address, unavailable);
        assert_eq!(app.session.contacts.owner(roster.primary()), Some(grant));
    }
    app.close().await;
    let mut app = Fixture::start(open(&home)).await;
    assert_eq!(app.session.contacts.views()[0].address, unavailable);
    assert_eq!(app.session.contacts.views()[0].label(), "Amy again");
    let current = EventBuilder::new(
        Kind::Metadata,
        json!({"nip05":name, "name":"Amy again"}).to_string(),
    )
    .custom_created_at(Timestamp::from_secs(104))
    .finalize(&keys)
    .unwrap();
    let serve = || server.friend(Some(roster.event()), Some(&current));
    let id = grant.contact;
    // A delayed HTTPS reassignment from the previous search policy cannot
    // remove the binding after the same list is reinstated.
    app.session.friend.resolver = Some(FixtureResolver::Mapping(app.view().account));
    app.start_search(Intent::Recheck(FriendId(0), id)).await;
    let late = timeout(LIMIT, app.session.friend.next()).await.unwrap();
    for enabled in [false, true] {
        app.nostr(crate::domain::nostr::NostrEdit::Search { index: 0, enabled })
            .await;
    }
    app.session.complete_friend(late).unwrap();
    assert_eq!(app.session.repository.bound_name(id).unwrap(), Some(name));
    assert!(app.commands.try_recv().is_err());
    app.start_search(Intent::Refresh(FriendId(1), id)).await;
    app.answer(&server, &roster).await;
    assert!(
        matches!(app.result(), Update::ContactResult(_, target, text, _) if target == id && text.contains("Already added"))
    );
    assert_eq!(app.session.contacts.views()[0].address, unavailable);
    for attempt in [2, 4] {
        app.session.friend.resolver = Some(FixtureResolver::Mapping(key));
        app.start_search(Intent::Recheck(FriendId(attempt), id))
            .await;
        timeout(LIMIT, async { tokio::join!(app.collect(), serve()) })
            .await
            .unwrap();
        assert!(
            matches!(app.result(), Update::ContactResult(_, target, text, _) if target == id && text.contains("Address verified"))
        );
        assert_eq!(app.session.contacts.views()[0].address, verified);
        if attempt == 2 {
            app.session.friend.resolver = Some(FixtureResolver::Timeout);
            app.start_search(Intent::Recheck(FriendId(3), id)).await;
            tokio::time::pause();
            app.collect().await;
            tokio::time::resume();
            assert!(
                matches!(app.result(), Update::ContactResult(_, target, text, _) if target == id && text.contains("Verification unavailable"))
            );
            assert_eq!(app.session.contacts.views()[0].address, unavailable);
        }
    }
    app.friend(Intent::Rename(
        FriendId(5),
        id,
        Some(Alias::new("Amy".into()).unwrap()),
    ))
    .await;
    assert!(matches!(app.result(), Update::Finished(..)));
    assert_eq!(app.session.contacts.views()[0].address, verified);
    let repeat = |request| Intent::Preview(FriendId(request), MaskedInput::new(name.into()));
    for (request, intent) in [(6, Intent::Recheck(FriendId(6), id)), (8, repeat(8))] {
        if request == 8 {
            // Only a separate, independently approved search can bind it again.
            app.session.friend.resolver = Some(FixtureResolver::Mapping(key));
            app.start_search(repeat(7)).await;
            timeout(LIMIT, async { tokio::join!(app.collect(), serve()) })
                .await
                .unwrap();
            let Update::Review(_, preview, _) = app.result() else {
                panic!("expected new address approval")
            };
            assert_eq!(preview.action, ApprovalAction::AlreadyAdded(id));
            app.friend(Intent::Confirm(
                FriendId(7),
                preview.action,
                KeyConfirmation::Compared(key),
            ))
            .await;
            assert!(matches!(app.result(), Update::Finished(..)));
            assert_eq!(app.session.contacts.views()[0].address, verified);
        }
        app.session.friend.resolver = Some(FixtureResolver::Mapping(app.view().account));
        app.friend(intent).await;
        assert!(matches!(app.result(), Update::Destinations(_, view)
            if view.account == Some(key) && view.name.as_deref() == Some(name)));
        app.friend(Intent::Search(FriendId(request), vec![])).await;
        assert_eq!(app.session.contacts.views()[0].address, unavailable);
        tokio::select! {
            _ = server.listener.accept() => panic!("followed changed mapping"),
            result = timeout(LIMIT, app.collect()) => result.unwrap(),
        }
        let Update::ContactResult(active, affected, text, _) = app.result() else {
            panic!("missing reassignment warning")
        };
        assert_eq!((active, affected), (FriendId(request), id));
        assert!(!text.contains("Amy"));
        assert!(
            text.contains("reassigned")
                && text.contains(name)
                && text.contains(&format!("contact #{}", id.get()))
        );
        assert_eq!(app.session.contacts.views()[0].address, None);
    }
    let rows = app.session.contacts.views();
    assert_eq!(rows[0].address, None);
    assert_eq!(rows[0].label(), "Amy");
    app.close().await;
    let book = open(&home);
    assert_eq!(book.bound_name(id).unwrap(), None);
    assert_eq!(book.owner(roster.primary()).unwrap(), Some(grant));
}

#[tokio::test]
async fn source_failures_report_partial_coverage_and_never_grant_access() {
    let home = tempfile::tempdir().unwrap();
    let expired = VerifiedInvitation::issue(
        &Keys::generate(),
        &iroh::SecretKey::generate(),
        Timestamp::from_secs(1),
    )
    .unwrap();
    let key = expired.account();
    let (book, server, _) = setup(&home, key).await;
    let mut app = Fixture::start(book).await;
    let mut forged = expired.event().clone();
    forged.content.push_str("untrusted response");
    for (id, event, status) in [
        (1, None, "no record"),
        (2, Some(&forged), "invalid signature"),
        (3, Some(expired.event()), "complete"),
    ] {
        app.start_search(Intent::Preview(FriendId(id), MaskedInput::new(key.npub())))
            .await;
        timeout(LIMIT, async {
            tokio::join!(app.collect(), server.friend(event, None))
        })
        .await
        .unwrap();
        let Update::DeviceListUnavailable(_, message, lines) = app.result() else {
            panic!("unexpected approval")
        };
        assert!(lines.iter().any(|line| line.contains(status)));
        assert_eq!(lines[0].contains("Partial coverage"), id == 2);
        assert_eq!(message.contains("expired"), id == 3);
        assert!(!lines.join(" ").contains("untrusted response"));
    }
    assert_eq!(app.session.contacts.len(), 0);
    app.close().await;
}
