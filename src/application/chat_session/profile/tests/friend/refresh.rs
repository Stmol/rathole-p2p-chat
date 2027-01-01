use super::*;
use crate::{
    application::chat_session::refresh::Event as RefreshEvent,
    domain::{contact::ContactId, friend::RefreshResult, nostr::NostrEdit},
    network::discovery::evidence::Evidence,
};
use futures_util::SinkExt;
use nostr::event::Event as Signed;
use tokio_tungstenite::tungstenite::Message;

fn profile(keys: &Keys, at: u64, content: serde_json::Value) -> Signed {
    EventBuilder::new(Kind::Metadata, content.to_string())
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(keys)
        .unwrap()
}

async fn start(home: &tempfile::TempDir, keys: &Keys) -> (Fixture, LocalRelay, Relay, ContactId) {
    let now = Timestamp::now();
    let roster = VerifiedInvitation::issue(
        keys,
        &iroh::SecretKey::generate(),
        now - Duration::from_secs(60),
    )
    .unwrap();
    let key = roster.account();
    let (mut book, server, relay) = setup(home, key).await;
    book.offline(|db, _| db.accept(roster.clone().confirm(key, now)?, |_, _| Ok(())))
        .unwrap();
    let contact = book.owner(roster.primary()).unwrap().unwrap().contact;
    (Fixture::start(book).await, server, relay, contact)
}

impl Fixture {
    fn enable(&mut self, relay: &Relay) {
        let id = RefreshId(RequestId(50));
        self.action(ReviewRefresh(id, vec![relay.clone()]));
        assert!(
            matches!(self.updates().last(),Some(RefreshReady(current,relays)) if *current==id && relays==std::slice::from_ref(relay))
        );
        self.action(ConfirmRefresh(id, vec![relay.clone()]));
        assert!(matches!(self.updates().last(),Some(RefreshSaved(current)) if *current==id));
        assert_eq!(self.view().refresh_relays, std::slice::from_ref(relay));
    }

    async fn wake(&mut self, now: Timestamp) {
        self.session.schedule_refresh().unwrap();
        let event = timeout(LIMIT, self.session.refresh.next()).await.unwrap();
        assert!(matches!(event, RefreshEvent::Wake));
        self.session.handle_refresh_at(event, now).unwrap();
    }

    async fn receive(&mut self, server: &LocalRelay, event: Option<&Signed>) -> RefreshEvent {
        let (reply, ()) = timeout(LIMIT, async {
            tokio::join!(
                self.session.refresh.next(),
                server.read(Kind::Metadata, event)
            )
        })
        .await
        .unwrap();
        assert!(matches!(reply, RefreshEvent::Completed(..)));
        reply
    }

    fn check(&self, id: ContactId) -> crate::storage::sqlite::profiles::refresh::RefreshCheck {
        *self
            .session
            .repository
            .current()
            .unwrap()
            .profiles
            .check(id)
            .unwrap()
    }
}

#[tokio::test]
async fn name_browsing_preempts_daily_work_until_cancellation() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let (mut app, server, relay, _) = start(&home, &keys).await;
    app.enable(&relay);
    let original = app.session.repository.current().unwrap().clone();
    app.wake(Timestamp::now()).await;
    let signed = profile(&keys, 100, json!({"name":"Bob"}));
    let late = app.receive(&server, Some(&signed)).await;
    let id = FriendId(1);
    app.friend(Intent::Preview(id, MaskedInput::new("Bob".into())))
        .await;
    assert!(matches!(app.result(), Update::Indexes(..)));
    app.friend(Intent::SearchNames(id, vec![relay])).await;
    let events = [&signed];
    timeout(LIMIT, async {
        tokio::join!(app.collect(), super::search::reply(&server, "Bob", &events))
    })
    .await
    .unwrap();
    assert!(matches!(app.result(), Update::Candidates(..)));
    app.session.handle_refresh(late).unwrap();
    app.session.schedule_refresh().unwrap();
    assert!(
        timeout(Duration::from_millis(40), app.session.refresh.next())
            .await
            .is_err()
    );
    assert_eq!(app.session.repository.current().unwrap(), &original);
    app.friend(Intent::Cancel(id)).await;
    app.wake(Timestamp::now()).await;
    let next = app.receive(&server, Some(&signed)).await;
    app.session.handle_refresh(next).unwrap();
    assert_ne!(app.session.repository.current().unwrap(), &original);
    app.close().await;
}

#[tokio::test]
async fn manual_profile_only_preserves_verified_friend_and_requires_explicit_address_recheck() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut app, server, relay, id) = start(&home, &keys).await;
    let name = "amy@example.test";
    let initial = profile(&keys, 90, json!({"nip05":name}));
    let binding = crate::storage::sqlite::evidence::Binding {
        account: key,
        name: crate::network::nip05::Identifier::parse(name).unwrap(),
        proof: Evidence::parse(key, &serde_json::to_string(&initial).unwrap()).unwrap(),
    };
    app.session
        .repository
        .offline(|db, s| db.set_binding(s, id, Some(&binding)))
        .unwrap();
    app.session
        .contacts
        .reconcile_profiles(&app.session.repository)
        .unwrap();
    app.session.contacts.verified_address(key, name.into());
    let grants = app.session.contacts.peers();
    let preview = |request| Intent::RefreshName(FriendId(request), id, key);
    app.friend(preview(1)).await;
    assert!(
        matches!(app.result(),Update::Destinations(_,d) if d.mode == crate::domain::friend::LookupMode::ProfileOnly && d.configured==std::slice::from_ref(&relay) && d.hints.is_empty() && d.name.is_none() && d.account==Some(key))
    );
    app.friend(Intent::Search(
        FriendId(1),
        vec![RelayHint::parse("wss://hint.test").unwrap()],
    ))
    .await;
    assert!(matches!(app.result(), Update::Failed(..)));
    app.start_search(preview(2)).await;
    let first = profile(&keys, 100, json!({"name":"New"}));
    let late = app.receive(&server, Some(&first)).await;
    app.friend(Intent::Cancel(FriendId(2))).await;
    app.start_search(preview(3)).await;
    app.session.handle_refresh(late).unwrap();
    assert!(
        app.session
            .repository
            .current()
            .unwrap()
            .profiles
            .cached(key)
            .is_none()
    );
    let removed = profile(&keys, 101, json!({}));
    let restored = profile(&keys, 102, json!({"nip05":name,"name":"Amy"}));
    for (request, event, label) in [
        (3, &first, Some("New")),
        (4, &removed, None),
        (5, &restored, Some("Amy")),
    ] {
        if request != 3 {
            app.start_search(preview(request)).await;
        }
        let reply = app.receive(&server, Some(event)).await;
        app.session.handle_refresh(reply).unwrap();
        assert!(
            matches!(app.result(), Update::ContactResult(_, target, text, _) if target == id && text.contains("Public profile checked"))
        );
        let row = &app.session.contacts.views()[0];
        assert_eq!(row.address, Some(Address::Unavailable(name.into())));
        assert_eq!(row.public_name.as_ref().map(Alias::as_str), label);
        assert!(
            app.session
                .repository
                .current()
                .unwrap()
                .profiles
                .check(id)
                .is_none()
        );
        assert_eq!(app.session.contacts.peers(), grants);
    }
    app.session.friend.resolver = Some(FixtureResolver::Mapping(key));
    app.start_search(Intent::Recheck(FriendId(6), id)).await;
    timeout(LIMIT, async {
        tokio::join!(app.collect(), server.friend(None, Some(&restored)))
    })
    .await
    .unwrap();
    assert!(
        matches!(app.result(), Update::ContactResult(_, target, text, _) if target == id && text.contains("Address verified"))
    );
    assert_eq!(
        app.session.contacts.views()[0].address,
        Some(Address::Verified(name.into()))
    );
    app.start_search(preview(7)).await;
    let reply = app.receive(&server, None).await;
    app.session.handle_refresh(reply).unwrap();
    assert!(
        matches!(app.result(), Update::ContactResult(FriendId(7), target, text, _) if target == id && text.contains("No profile returned"))
    );
    app.friend(Intent::Rename(
        FriendId(8),
        id,
        Some(Alias::new("Mine".into()).unwrap()),
    ))
    .await;
    assert!(matches!(app.result(), Update::Finished(FriendId(8), _, _)));
    assert_eq!(
        app.session.contacts.views()[0].refresh.unwrap().result,
        RefreshResult::Empty
    );
    assert!(app.view().refresh_relays.is_empty());
    app.session.friend.resolver = Some(FixtureResolver::Mapping(key));
    app.start_search(Intent::Recheck(FriendId(9), id)).await;
    timeout(LIMIT, async {
        tokio::join!(app.collect(), server.friend(None, Some(&restored)))
    })
    .await
    .unwrap();
    assert_eq!(
        app.session.contacts.views()[0].refresh.unwrap().result,
        RefreshResult::Success
    );
    app.enable(&relay);
    app.wake(Timestamp::now()).await;
    let reply = app.receive(&server, None).await;
    app.session.handle_refresh(reply).unwrap();
    assert_eq!(app.check(id).result, RefreshResult::Empty);
    let fresh = profile(&keys, 103, json!({"name":"Confirmed"}));
    app.start_search(Intent::Refresh(FriendId(10), id)).await;
    timeout(LIMIT, async {
        tokio::join!(app.collect(), server.friend(None, Some(&fresh)))
    })
    .await
    .unwrap();
    assert_eq!(app.check(id).result, RefreshResult::Success);
    assert_eq!(
        app.session.contacts.views()[0]
            .public_name
            .as_ref()
            .unwrap()
            .as_str(),
        "Confirmed"
    );
    app.close().await;
    assert_eq!(
        open(&home)
            .current()
            .unwrap()
            .profiles
            .check(id)
            .unwrap()
            .result,
        RefreshResult::Success
    );
}

#[tokio::test]
async fn daily_refresh_preserves_history_and_resumes_after_empty_and_failed_checks() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut app, server, relay, id) = start(&home, &keys).await;
    app.friend(Intent::Rename(
        FriendId(1),
        id,
        Some(Alias::new("Private".into()).unwrap()),
    ))
    .await;
    let original = app.session.contacts.peers();
    let primary = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate();
    let revocation = peer_id_from_secret(&other);
    let at = Timestamp::now().as_secs();
    let barriers = [
        test_roster(&keys, &[&primary, &other], &[], at - 2),
        test_roster(&keys, &[&primary], &[revocation], at - 1),
        test_roster(&keys, &[&primary], &[], at - 1),
    ]
    .map(|roster| {
        Evidence::parse(key, &roster.into_verified(Timestamp::now()).unwrap().json()).unwrap()
    });
    app.session
        .repository
        .offline(|db, s| db.remember(s, key, &barriers))
        .unwrap();
    app.enable(&relay);
    let mut now = Timestamp::now();
    let signed = profile(&keys, 100, json!({"display_name":"Renamed"}));
    let interrupted = profile(&keys, 101, json!({"name":"Interrupted"}));
    let conflict = profile(&keys, 101, json!({"name":"Competing"}));
    let unsafe_body = profile(&keys, 102, json!({"name":"nsec1test"}));
    for (index, result, hours) in [
        (0, RefreshResult::Success, 24),
        (1, RefreshResult::Empty, 24),
        (2, RefreshResult::Failure, 1),
        (3, RefreshResult::Failure, 24),
        (4, RefreshResult::Failure, 24),
    ] {
        app.wake(now).await;
        let reply = match index {
            0 => app.receive(&server, Some(&signed)).await,
            1 => app.receive(&server, None).await,
            2 => {
                timeout(LIMIT, async {
                    tokio::join!(app.session.refresh.next(), async {
                        let (mut socket, req) = server.request().await;
                        socket
                            .send(Message::text(
                                json!(["EVENT", req[1], interrupted]).to_string(),
                            ))
                            .await
                            .unwrap();
                    })
                })
                .await
                .unwrap()
                .0
            }
            3 => app.receive(&server, Some(&conflict)).await,
            _ => app.receive(&server, Some(&unsafe_body)).await,
        };
        app.session.handle_refresh_at(reply, now).unwrap();
        now = now + Duration::from_secs(hours * 3600);
        assert_eq!(app.check(id).next_eligible(), now);
        assert_eq!(app.check(id).result, result);
        if index == 0 {
            app.wake(now - Duration::from_secs(30)).await;
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(30)).await;
            tokio::time::resume();
            continue;
        }
        app.close().await;
        app = Fixture::start(open(&home)).await;
        let row = &app.session.contacts.views()[0];
        assert_eq!(row.label(), "Private");
        assert_eq!(row.public_name.as_ref().unwrap().as_str(), "Renamed");
        assert_eq!(row.refresh.unwrap().result, result);
        assert_eq!(app.check(id).next_eligible(), now);
        assert_eq!(app.session.contacts.peers(), original);
        let history = &app
            .session
            .repository
            .current()
            .unwrap()
            .discovery
            .evidence
            .history[&key];
        assert!(barriers.iter().all(|e| history.contains(e)));
        assert!(history.iter().all(|e| e.event().id != unsafe_body.id));
        if index >= 3 {
            for event in [&interrupted, &conflict] {
                assert!(history.iter().any(|e| e.event().id == event.id));
            }
        }
    }
    app.action(StopRefresh(RequestId(60)));
    app.close().await;
    let book = open(&home);
    assert!(book.current().unwrap().profiles.check(id).is_none());
    assert!(book.current().unwrap().profiles.refresh_relays().is_empty());
    assert_eq!(
        book.current()
            .unwrap()
            .profiles
            .cached(key)
            .unwrap()
            .metadata()
            .id(),
        signed.id
    );
}

#[tokio::test]
async fn daily_queries_require_capacity_and_explicit_current_operators() {
    use crate::application::discovery::refresh::{Request, Scope};
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut app, server, relay, id) = start(&home, &keys).await;
    let (second, additional) = LocalRelay::start(key).await;
    let search = |index, enabled| NostrEdit::Search { index, enabled };
    app.enable(&relay);
    app.nostr(NostrEdit::Add(additional.as_str().into())).await;
    app.nostr(search(1, true)).await;
    assert_eq!(app.view().refresh_relays, std::slice::from_ref(&relay));
    let mut snapshot = app.session.repository.current().unwrap().clone();
    let policy = app.session.settings.settings().nostr();
    let proof = Evidence::parse(key, &snapshot.approval(key).unwrap().event()).unwrap();
    let rows =
        snapshot.discovery.evidence.remaining() - crate::network::discovery::MAX_MESSAGES + 1;
    snapshot
        .discovery
        .evidence
        .history
        .insert(key, vec![proof; rows]);
    let request = Request::new(&snapshot, policy, id, key, Scope::Daily).unwrap();
    let completion = tokio::select! {
        _=server.listener.accept()=>panic!("query exceeded evidence capacity"),
        reply=request.dispatch(&snapshot,policy).unwrap()=>reply,
    };
    let now = Timestamp::now();
    let report = completion
        .apply(&mut app.session.repository, policy, now)
        .unwrap();
    assert!(report.warning.unwrap().contains("Insufficient"));
    assert_eq!(app.check(id).result, RefreshResult::Failure);
    app.wake(app.check(id).next_eligible()).await;
    let late = tokio::select! {
        _=second.listener.accept()=>panic!("new operator received background query"),
        reply=app.receive(&server,None)=>reply,
    };
    app.session.settings.fail_write_after(0);
    let response = app.nostr(search(0, false)).await;
    assert!(
        matches!(response.last(), Some(UiCommand::SettingsError(message)) if message.contains("withdrawn"))
    );
    assert!(app.view().refresh_relays.is_empty());
    assert!(app.view().sources.contains(&relay));
    app.session.handle_refresh(late).unwrap();
    app.close().await;
    let mut app = Fixture::start(open(&home)).await;
    assert!(app.view().refresh_relays.is_empty());
    assert!(
        app.session
            .repository
            .current()
            .unwrap()
            .profiles
            .check(id)
            .is_none()
    );
    app.enable(&relay);
    app.nostr(search(0, false)).await;
    app.nostr(search(0, true)).await;
    assert!(app.view().refresh_relays.is_empty());
    app.enable(&relay);
    app.nostr(NostrEdit::Remove { index: 0 }).await;
    app.nostr(NostrEdit::Add(relay.as_str().into())).await;
    app.nostr(search(1, true)).await;
    assert!(app.view().refresh_relays.is_empty());
    app.close().await;
}

#[tokio::test]
async fn partial_coverage_and_database_contention_do_not_resume_an_uncommitted_check() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut app, server, relay, id) = start(&home, &keys).await;
    let (other, second) = LocalRelay::start(key).await;
    app.nostr(NostrEdit::Add(second.as_str().into())).await;
    app.nostr(NostrEdit::Search {
        index: 1,
        enabled: true,
    })
    .await;
    let review = RefreshId(RequestId(7));
    let selected = vec![relay, second];
    app.action(ReviewRefresh(review, selected.clone()));
    app.action(ConfirmRefresh(review, selected));
    let now = Timestamp::now();
    app.wake(now).await;
    let first = profile(&keys, 100, json!({"name":"Good"}));
    let (reply, _) = tokio::join!(app.receive(&server, Some(&first)), async {
        drop(other.request().await)
    });
    app.session.handle_refresh_at(reply, now).unwrap();
    assert_eq!(app.check(id).result, RefreshResult::Success);
    assert!(app.commands.try_iter().any(
        |c| matches!(c,UiCommand::ContactStatus(contact, message) if contact == id && message.contains("partial coverage"))
    ));
    let due = app.check(id).next_eligible();
    app.wake(due).await;
    let newer = profile(&keys, 200, json!({"name":"Not saved"}));
    let (reply, ()) = tokio::join!(
        app.receive(&server, Some(&newer)),
        other.read(Kind::Metadata, None)
    );
    let before = app.session.repository.current().unwrap().clone();
    let db = rusqlite::Connection::open(home.path().join("rathole.db")).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    app.session.handle_refresh_at(reply, due).unwrap();
    db.execute_batch("ROLLBACK").unwrap();
    assert!(app.session.refresh.paused.is_some());
    assert!(app.commands.try_iter().any(
        |c| matches!(c,UiCommand::ContactStatus(contact, message) if contact == id && message.contains("Verify storage"))
    ));
    app.session.schedule_refresh().unwrap();
    assert!(
        timeout(Duration::from_millis(50), app.session.refresh.next())
            .await
            .is_err()
    );
    app.close().await;
    assert_eq!(open(&home).current().unwrap(), &before);
}

#[tokio::test]
async fn foreground_reviews_stop_and_last_removal_preempt_due_results() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let check = profile(&keys, 100, json!({"name":"Late"}));
    let now = Timestamp::now();
    let primary = iroh::SecretKey::generate();
    let (mut book, server, relay) = setup(&home, key).await;
    let original = test_roster(&keys, &[&primary], &[], now.as_secs() - 60);
    book.offline(|db, _| db.accept(original, |_, _| Ok(())))
        .unwrap();
    let grant = book.owner(&peer_id_from_secret(&primary)).unwrap().unwrap();
    let id = grant.contact;
    let mut app = Fixture::start(book).await;
    app.enable(&relay);
    app.nostr(NostrEdit::Publish {
        index: 0,
        enabled: true,
    })
    .await;
    app.wake(now).await;
    let late = app.receive(&server, Some(&check)).await;
    let request = PublishId(RequestId(8));
    app.action(ReviewPublication(
        request,
        devices(vec![relay.clone()], Retry::Once),
        vec![],
    ));
    app.advance().await;
    assert!(matches!(app.updates().last(), Some(PublicationReady(..))));
    app.session.handle_refresh(late).unwrap();
    app.session.schedule_refresh().unwrap();
    assert!(
        timeout(Duration::from_millis(50), app.session.refresh.next())
            .await
            .is_err()
    );
    app.action(Cancel);
    app.wake(now).await;
    let late = app.receive(&server, Some(&check)).await;
    app.friend(Intent::Refresh(FriendId(1), id)).await;
    app.session.handle_refresh(late).unwrap();
    assert!(matches!(app.result(), Update::Destinations(..)));
    app.session.schedule_refresh().unwrap();
    assert!(
        timeout(Duration::from_millis(50), app.session.refresh.next())
            .await
            .is_err()
    );
    let newer = test_roster(
        &keys,
        &[&primary, &iroh::SecretKey::generate()],
        &[],
        now.as_secs() - 1,
    )
    .into_verified(now)
    .unwrap();
    app.friend(Intent::Search(FriendId(1), vec![])).await;
    app.answer(&server, &newer).await;
    assert!(matches!(app.result(), Update::Review(..)));
    app.session.schedule_refresh().unwrap();
    assert!(
        timeout(Duration::from_millis(50), app.session.refresh.next())
            .await
            .is_err()
    );
    app.friend(Intent::Confirm(
        FriendId(1),
        ApprovalAction::Update(id),
        KeyConfirmation::Pinned,
    ))
    .await;
    assert!(matches!(app.result(), Update::Finished(..)));
    app.wake(now).await;
    let late = app.receive(&server, Some(&check)).await;
    app.action(StopRefresh(RequestId(9)));
    app.enable(&relay);
    app.wake(now).await;
    app.session.handle_refresh(late).unwrap();
    let late = app.receive(&server, Some(&check)).await;
    assert!(
        app.session
            .repository
            .current()
            .unwrap()
            .profiles
            .cached(key)
            .is_none()
    );
    app.session
        .handle_effect(UiEffect::RemoveContact(id))
        .await
        .unwrap();
    app.session.schedule_refresh().unwrap();
    assert!(
        timeout(Duration::from_millis(50), app.session.refresh.next())
            .await
            .is_err()
    );
    let regranted = test_roster(
        &keys,
        &[&primary],
        &[newer.peers()[1].clone()],
        now.as_secs(),
    );
    app.session
        .repository
        .offline(|db, _| db.accept(regranted, |_, _| Ok(())))
        .unwrap();
    assert_ne!(
        app.session
            .repository
            .owner(&peer_id_from_secret(&primary))
            .unwrap()
            .unwrap()
            .id,
        grant.id
    );
    app.session
        .contacts
        .reconcile_profiles(&app.session.repository)
        .unwrap();
    app.session.handle_refresh(late).unwrap();
    app.close().await;
    let book = open(&home);
    let snapshot = book.current().unwrap();
    assert!(snapshot.profiles.cached(key).is_none());
    assert!(snapshot.profiles.check(id).is_none());
    assert!(!snapshot.approval(key).unwrap().active().is_empty());
}

#[tokio::test]
async fn hidden_manual_response_cannot_commit_under_replaced_consent() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut app, server, relay, id) = start(&home, &keys).await;
    app.enable(&relay);
    app.start_search(Intent::RefreshName(FriendId(1), id, key))
        .await;
    let late = app
        .receive(&server, Some(&profile(&keys, 100, json!({"name":"Late"}))))
        .await;
    app.action(HoldReview);
    app.action(StopRefresh(RequestId(42)));
    assert!(matches!(app.result(), Update::Failed(FriendId(1), _, _)));
    app.enable(&relay);
    app.session.handle_refresh(late).unwrap();
    app.start_search(Intent::Refresh(FriendId(2), id)).await;
    let event = profile(&keys, 101, json!({"name":"Delayed combined result"}));
    let (late, ()) = timeout(LIMIT, async {
        tokio::join!(app.session.friend.next(), server.friend(None, Some(&event)))
    })
    .await
    .unwrap();
    app.action(HoldReview);
    app.action(StopRefresh(RequestId(43)));
    assert!(matches!(app.result(), Update::Failed(FriendId(2), _, _)));
    app.enable(&relay);
    app.session.complete_friend(late).unwrap();
    app.action(HoldReview);
    app.session.invalidate_profile(true, true);
    app.session.schedule_refresh().unwrap();
    assert!(
        timeout(Duration::from_millis(50), app.session.refresh.next())
            .await
            .is_err()
    );
    app.action(Cancel);
    app.wake(Timestamp::now()).await;
    let snapshot = app.session.repository.current().unwrap();
    assert!(snapshot.profiles.cached(key).is_none());
    assert!(snapshot.profiles.check(id).is_none());
    app.close().await;
}

#[tokio::test]
async fn safe_successor_below_an_unsafe_winner_still_blocks_replay_after_restart() {
    for combined in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let keys = Keys::generate();
        let key = AccountId::from_public_key(keys.public_key()).unwrap();
        let (mut app, server, _, id) = start(&home, &keys).await;
        let first = profile(&keys, 100, json!({"name":"Original"}));
        let second = profile(&keys, 101, json!({"name":"Safe"}));
        let unsafe_event = profile(&keys, 102, json!({"name":"nsec1test"}));
        app.start_search(Intent::RefreshName(FriendId(1), id, key))
            .await;
        let reply = app.receive(&server, Some(&first)).await;
        app.session.handle_refresh(reply).unwrap();
        let (other, relay) = LocalRelay::start(key).await;
        app.nostr(NostrEdit::Add(relay.as_str().into())).await;
        app.nostr(NostrEdit::Search {
            index: 1,
            enabled: true,
        })
        .await;
        if combined {
            app.start_search(Intent::Refresh(FriendId(2), id)).await;
            timeout(LIMIT, async {
                tokio::join!(
                    app.collect(),
                    server.friend(None, Some(&second)),
                    other.friend(None, Some(&unsafe_event))
                )
            })
            .await
            .unwrap();
        } else {
            app.start_search(Intent::RefreshName(FriendId(2), id, key))
                .await;
            let (response, ()) = tokio::join!(
                app.receive(&server, Some(&second)),
                other.read(Kind::Metadata, Some(&unsafe_event))
            );
            app.session.handle_refresh(response).unwrap();
        }
        app.close().await;
        let mut app = Fixture::start(open(&home)).await;
        let snapshot = app.session.repository.current().unwrap();
        assert_eq!(
            snapshot.profiles.cached(key).unwrap().metadata().id(),
            first.id
        );
        let history = &snapshot.discovery.evidence.history[&key];
        assert!(history.iter().any(|e| e.event().id == second.id));
        assert!(history.iter().all(|e| e.event().id != unsafe_event.id));
        app.start_search(Intent::RefreshName(FriendId(3), id, key))
            .await;
        let (replay, ()) = tokio::join!(
            app.receive(&server, Some(&first)),
            other.read(Kind::Metadata, None)
        );
        app.session.handle_refresh(replay).unwrap();
        assert!(
            matches!(app.result(), Update::ContactResult(FriendId(3), target, text, _) if target == id && !text.contains("Public profile checked"))
        );
        app.close().await;
    }
}

#[tokio::test]
async fn stalled_daily_read_keeps_chat_responsive_and_shutdown_closes_socket() {
    use futures_util::StreamExt;
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let primary = iroh::SecretKey::generate();
    let peer = peer_id_from_secret(&primary);
    let account = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut book, server, relay) = setup(&home, account).await;
    let roster = test_roster(&keys, &[&primary], &[], Timestamp::now().as_secs());
    book.offline(|db, _| db.accept(roster, |_, _| Ok(())))
        .unwrap();
    let grant = book.owner(&peer).unwrap().unwrap();
    let local = book.current().unwrap().local.peer().clone();
    let mut app = Fixture::start(book).await;
    let (bob, client, mut incoming, _events) = ChatTransport::start_with_config(
        primary,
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
    bob.replace_contacts([(local.clone(), grant)])
        .await
        .unwrap();
    timeout(LIMIT, async {
        while client.connection_state(&local, grant).await
            != Some(ContactConnectionState::Connected)
            || app.session.client.connection_state(&peer, grant).await
                != Some(ContactConnectionState::Connected)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    app.enable(&relay);
    app.session.schedule_refresh().unwrap();
    let session = ChatSession {
        shutdown_tx: app.stop,
        join: tokio::spawn(app.session.run()),
    };
    let (mut socket, req) = timeout(LIMIT, server.request()).await.unwrap();
    assert_eq!(req[2]["authors"], json!([account.hex()]));
    assert_eq!(req[2]["kinds"], json!([0]));
    app.effects
        .send(UiEffect::SendText {
            contact_id: grant.contact,
            body: "online".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        timeout(LIMIT, incoming.recv()).await.unwrap().unwrap().body,
        "online"
    );
    timeout(LIMIT, async {
        while !matches!(
            recv_command(&app.commands).await,
            UiCommand::OutgoingSettled {
                delivery: DeliveryState::Delivered,
                ..
            }
        ) {}
        session.shutdown().await.unwrap();
    })
    .await
    .unwrap();
    assert!(!matches!(
        timeout(LIMIT, socket.next()).await.unwrap(),
        Some(Ok(_))
    ));
    bob.shutdown().await.unwrap();
    let book = open(&home);
    assert_eq!(book.owner(&peer).unwrap(), Some(grant));
    assert!(
        book.current()
            .unwrap()
            .profiles
            .check(grant.contact)
            .is_none()
    );
}
