mod friend;
mod settings;
use super::super::{
    ChatSession, ChatSessionStartup, Contacts, UiEffect,
    tests::{connect_routes, recv_command},
};
use super::*;
use crate::{
    application::discovery::tests::LocalRelay,
    domain::{
        account_profile::{
            Coverage, Kind, PublicationChoice, PublicationTargets, RequestId, Retry,
        },
        connection::ContactConnectionState,
        contact::Alias,
        nostr::{NostrRow, Relay},
        profile::PublicProfile,
        relay::RelaySource,
    },
    invitation::{KIND, test_roster},
    network::{
        chat::{ChatTransport, ChatTransportConfig},
        identity::{peer_id_from_secret, restore_secret},
    },
    storage::{ProfileLock, StorageProfile, account, sqlite::Edit},
};
use ProfileIntent::*;
use ProfileUpdate::*;
use std::sync::mpsc::Receiver;
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};

const PROFILE: StorageProfile = StorageProfile::DevFile;
const LIMIT: Duration = Duration::from_secs(5);

struct Fixture {
    session: SessionRuntime<ContactBook>,
    commands: Receiver<UiCommand>,
    effects: mpsc::Sender<UiEffect>,
    stop: oneshot::Sender<()>,
}
impl Fixture {
    async fn close(self) {
        self.session.transport.shutdown().await.unwrap();
    }
    async fn start(book: ContactBook) -> Self {
        Self::direct(book, crate::network::chat::IrohPathMode::DirectOnly).await
    }
    async fn direct(book: ContactBook, saved: crate::network::chat::IrohPathMode) -> Self {
        let lock = book.lock.clone();
        let mut settings = lock.settings(PROFILE).unwrap().adopt(lock.clone()).unwrap();
        let mode = crate::network::chat::IrohPathMode::DirectOnly;
        settings
            .save(settings.settings().with_policy(saved, vec![]).unwrap())
            .unwrap();
        let (identity, _) = account::bootstrap(PROFILE, &lock).unwrap();
        let startup = ChatSessionStartup {
            secret_key: restore_secret(identity.device.as_ref()).unwrap(),
            contacts: Contacts::from_snapshot(book.current().unwrap()),
            repository: book,
            settings,
            temporary_mode: saved != mode,
            transport: ChatTransportConfig {
                path_mode: mode,
                ..Default::default()
            },
        };
        let (effects, rx) = mpsc::channel(16);
        let (tx, commands) = std::sync::mpsc::channel();
        let (stop, shutdown) = oneshot::channel();
        Self {
            session: startup.bind(rx, tx, shutdown).await.unwrap(),
            commands,
            effects,
            stop,
        }
    }
    fn action(&mut self, intent: ProfileIntent) {
        self.session.handle_profile(intent).unwrap();
    }
    fn updates(&self) -> Vec<ProfileUpdate> {
        self.commands
            .try_iter()
            .filter_map(|command| match command {
                UiCommand::Profile(result) => Some(result),
                _ => None,
            })
            .collect()
    }
    async fn advance(&mut self) {
        let event = timeout(LIMIT, self.session.profile.next()).await.unwrap();
        self.session.handle_profile_event(event).unwrap();
    }
    fn view(&self) -> ProfileView {
        self.session
            .repository
            .profile_view(self.session.settings.settings().nostr())
            .unwrap()
    }
}
fn open(home: &tempfile::TempDir) -> ContactBook {
    ContactBook::open_locked(PROFILE, ProfileLock::acquire(home.path()).unwrap()).unwrap()
}
fn devices(relays: Vec<Relay>, retry: Retry) -> PublicationChoice {
    PublicationChoice {
        name: None,
        devices: Some(PublicationTargets { relays, retry }),
    }
}
fn configure(book: &mut ContactBook, relays: &[Relay]) {
    let rows = relays
        .iter()
        .map(|relay| NostrRow::new(relay.as_str(), RelaySource::User, false, true).unwrap())
        .collect();
    book.save_nostr_policy(NostrPolicy::new(1, rows).unwrap())
        .unwrap();
}

#[tokio::test]
async fn offline_setup_and_single_use_sharing_never_copy_on_failed_or_stale_review() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (server, local) = LocalRelay::start(account).await;
    configure(
        &mut book,
        &[
            local,
            Relay::saved("wss://public.example").unwrap(),
            Relay::saved("wss://private.example").unwrap(),
        ],
    );
    let mut app = Fixture::start(book).await;
    assert!(app.view().name.is_none());
    assert!(app.session.profile.wake.is_none());
    let name = Alias::new("Zoë".into()).unwrap();
    let id = RequestId(1);
    app.action(Save(id, name.clone()));
    assert_eq!(app.view().name, Some(name.clone()));
    app.action(Copy(id));
    assert_eq!(app.session.profile.clipboard, [account.npub()]);
    assert!(matches!(
        app.updates().as_slice(),
        [Snapshot(_), Saved(_), Snapshot(_), Copied(_)]
    ));
    let hints = app.view().hints;
    assert_eq!(hints.len(), 2);
    let selected = vec![hints[0].clone()];
    let review = ShareId(RequestId(2));
    app.action(ReviewShare(review, hints));
    app.advance().await;
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    app.action(ReviewShare(review, selected.clone()));
    app.action(Cancel);
    assert!(app.session.profile.checking.is_none());
    app.action(ConfirmShare(review, selected.clone()));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    app.action(ReviewShare(review, selected.clone()));
    app.advance().await;
    app.action(ConfirmShare(review, vec![]));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    app.action(ReviewShare(review, selected.clone()));
    app.advance().await;
    let Some(ShareReady(_, preview)) = app.updates().pop() else {
        panic!("missing preview")
    };
    app.action(ConfirmShare(review, selected.clone()));
    assert_eq!(
        PublicProfile::parse(&app.session.profile.clipboard[1]).unwrap(),
        preview
    );
    assert_eq!(preview.hints(), selected);
    app.action(ConfirmShare(review, selected));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    app.session.profile.fail_copy = true;
    app.action(Copy(id));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert_eq!(app.session.profile.clipboard.len(), 2);
    assert!(
        timeout(Duration::from_millis(25), server.listener.accept())
            .await
            .is_err()
    );
    app.close().await;
    let mut app = Fixture::start(open(&home)).await;
    assert_eq!(app.view().name, Some(name));
    app.action(Save(id, Alias::new("nsec1blocked".into()).unwrap()));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert!(app.view().publication.is_none());
    app.session.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn pending_cannot_open_and_linked_cannot_control_publication() {
    let home = tempfile::tempdir().unwrap();
    let lock = ProfileLock::acquire(home.path()).unwrap();
    let (identity, _) = account::bootstrap(PROFILE, &lock).unwrap();
    let device = restore_secret(identity.device.as_ref()).unwrap();
    let primary = iroh::SecretKey::generate();
    let keys = nostr::key::Keys::generate();
    let owner = crate::domain::identity::AccountId::from_public_key(keys.public_key()).unwrap();
    account::request(PROFILE, &lock, owner).unwrap();
    assert!(account::bootstrap(PROFILE, &lock).is_err());
    account::link(
        PROFILE,
        &lock,
        test_roster(&keys, &[&primary, &device], &[], Timestamp::now().as_secs()),
    )
    .unwrap();
    drop(lock);
    let mut app = Fixture::start(open(&home)).await;
    assert_eq!(app.view().role, ProfileRole::Linked);
    assert!(app.view().targets.is_empty());
    app.nostr(crate::domain::nostr::NostrEdit::Add(
        "ws://127.0.0.1:7777".into(),
    ))
    .await;
    let index = app.session.settings.settings().nostr().rows().len() - 1;
    app.nostr(crate::domain::nostr::NostrEdit::Publish {
        index,
        enabled: true,
    })
    .await;
    assert!(app.view().targets.is_empty());
    let id = RequestId(7);
    app.action(Copy(id));
    assert_eq!(app.session.profile.clipboard, [owner.npub()]);
    for intent in [
        ReviewPublication(PublishId(id), devices(vec![], Retry::Once), vec![]),
        ConfirmPublication(PublishId(id), devices(vec![], Retry::Once)),
        Stop(id, Kind::Roster),
        Stop(id, Kind::Metadata),
    ] {
        app.action(intent);
        assert!(
            matches!(app.updates().last(),Some(Failed(_,message)) if message.contains("primary"))
        );
    }
    app.session.transport.shutdown().await.unwrap();
}

#[tokio::test]
async fn approved_exact_bytes_resume_after_restart_without_profile_and_only_once() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (first, a) = LocalRelay::start(account).await;
    let (second, b) = LocalRelay::start(account).await;
    let targets = vec![a, b];
    configure(&mut book, &targets);
    let mut app = Fixture::start(book).await;
    let id = PublishId(RequestId(4));
    let review = ReviewPublication(id, devices(targets.clone(), Retry::Once), vec![]);
    let confirm = ConfirmPublication(id, devices(targets.clone(), Retry::Once));
    app.action(review.clone());
    app.action(Cancel);
    app.action(confirm.clone());
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    app.action(review.clone());
    app.advance().await;
    app.action(ConfirmPublication(
        id,
        devices(targets, Retry::RetryTransient),
    ));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert!(app.session.profile.wake.is_none());
    app.action(review.clone());
    app.advance().await;
    app.action(confirm.clone());
    // Let credentials finish but change the settings before the writer
    // consumes the public result.
    let checked = timeout(LIMIT, app.session.profile.next()).await.unwrap();
    let path = app.session.settings.config_path();
    let original = std::fs::read(path).unwrap();
    std::fs::write(path, b"version = ").unwrap();
    app.session.handle_profile_event(checked).unwrap();
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert!(app.view().publication.is_none());
    std::fs::write(app.session.settings.config_path(), original).unwrap();
    assert!(app.session.blocked.is_some());
    app.close().await;
    let mut app = Fixture::start(open(&home)).await;
    app.action(review);
    app.advance().await;
    let Some(Preview::Publication(_, review)) = &app.session.profile.preview else {
        panic!("missing review")
    };
    let bytes = review.signed_event();
    app.action(confirm);
    app.advance().await;
    app.action(Cancel);
    assert!(app.session.profile.wake.is_some());
    app.close().await;
    let mut app = Fixture::start(open(&home)).await;
    app.advance().await;
    let (accepted, refused, ()) = timeout(LIMIT, async {
        tokio::join!(first.write(KIND, true), second.write(KIND, false), async {
            // Commit the first result immediately, even while the other
            // sender is revalidating its reservation after the handshake.
            app.advance().await;
            app.advance().await;
        })
    })
    .await
    .unwrap();
    assert_eq!(serde_json::to_string(&accepted).unwrap(), bytes);
    assert_eq!(accepted, refused);
    let status = app.view().publication.unwrap();
    assert_eq!(status.coverage, Coverage::Partial);
    assert!(status.targets.iter().all(|target| matches!(
        target.outcome,
        crate::domain::account_profile::Outcome::Accepted
            | crate::domain::account_profile::Outcome::Failed
    )));
    app.close().await;
    let mut app = Fixture::start(open(&home)).await;
    app.advance().await;
    assert!(app.session.profile.sending.is_empty());
    app.action(Stop(RequestId(5), Kind::Roster));
    assert!(app.view().publication.is_none());
    app.session.transport.shutdown().await.unwrap();
}

fn hold_identity(home: &tempfile::TempDir) -> std::fs::File {
    let identity = std::fs::File::options()
        .read(true)
        .write(true)
        .open(home.path().join("identity.lock"))
        .unwrap();
    identity.try_lock().unwrap();
    identity
}

#[tokio::test]
async fn review_and_approval_waits_are_cancellable_without_writing_or_dispatching() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    configure(&mut book, std::slice::from_ref(&relay));
    let mut app = Fixture::start(book).await;
    let id = PublishId(RequestId(1));
    let prepare = ReviewPublication(id, devices(vec![relay.clone()], Retry::Once), vec![]);
    let approve = ConfirmPublication(id, devices(vec![relay], Retry::Once));
    for action in [prepare.clone(), approve.clone()] {
        let identity = hold_identity(&home);
        let before = app.session.repository.current().unwrap().clone();
        let started = std::time::Instant::now();
        app.action(action.clone());
        assert!(
            timeout(Duration::from_millis(100), app.session.profile.next())
                .await
                .is_err()
        );
        app.action(Cancel);
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(identity);
        assert!(app.session.profile.checking.is_none());
        assert!(
            timeout(Duration::from_millis(100), server.listener.accept())
                .await
                .is_err()
        );
        assert_eq!(
            account::reopen(&app.session.repository.lock)
                .unwrap()
                .load()
                .unwrap(),
            before
        );
        if action == prepare {
            app.action(prepare.clone());
            app.advance().await;
            assert!(matches!(app.updates().last(), Some(PublicationReady(..))));
        }
    }
    assert!(app.view().publication.is_none());
    app.close().await;
}

#[tokio::test]
async fn identity_lock_wait_does_not_block_edits_or_session_shutdown() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    configure(&mut book, std::slice::from_ref(&relay));
    book.review_publication(vec![relay], Retry::Once)
        .unwrap()
        .approve(&mut book)
        .unwrap();
    let mut app = Fixture::start(book).await;
    let identity = hold_identity(&home);
    app.advance().await;
    // On the single-thread executor a blocking lock attempt would prevent
    // the timer and shutdown signal from being polled for five seconds.
    let started = std::time::Instant::now();
    assert!(
        timeout(Duration::from_millis(100), app.session.profile.next())
            .await
            .is_err()
    );
    app.action(Save(
        RequestId(1),
        Alias::new("While waiting".into()).unwrap(),
    ));
    assert!(matches!(app.updates().last(), Some(Saved(_))));
    let session = ChatSession {
        shutdown_tx: app.stop,
        join: tokio::spawn(app.session.run()),
    };
    session.shutdown().await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(identity);
    assert!(
        timeout(Duration::from_millis(100), server.listener.accept())
            .await
            .is_err()
    );
    let book = open(&home);
    let status = book.status_at(Timestamp::now()).unwrap().unwrap();
    assert_eq!(status.targets[0].attempts, 1);
    assert!(status.targets[0].due.is_none());
}

#[tokio::test]
async fn stalled_publication_and_search_do_not_block_chat_shutdown_or_repeat_sends() {
    use crate::domain::friend::{FriendId, FriendIntent, FriendUpdate, MaskedInput};
    use futures_util::StreamExt;
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (server, relay) = LocalRelay::start(account).await;
    let row = NostrRow::new(relay.as_str(), RelaySource::User, true, true).unwrap();
    book.save_nostr_policy(NostrPolicy::new(1, vec![row]).unwrap())
        .unwrap();
    let remote = iroh::SecretKey::generate();
    let peer = peer_id_from_secret(&remote);
    book.offline(|db, snapshot| db.apply(snapshot, Edit::Add(peer.clone())))
        .unwrap();
    let grant = book.owner(&peer).unwrap().unwrap();
    let local = book.current().unwrap().local.peer().clone();
    let mut app = Fixture::start(book).await;
    let (bob, client, mut incoming, _events) =
        ChatTransport::start_with_config(remote, [], ChatTransportConfig::default(), vec![])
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
    let id = PublishId(RequestId(1));
    app.action(ReviewPublication(
        id,
        devices(vec![relay.clone()], Retry::Once),
        vec![],
    ));
    app.advance().await;
    app.action(ConfirmPublication(id, devices(vec![relay], Retry::Once)));
    app.advance().await;
    let session = ChatSession {
        shutdown_tx: app.stop,
        join: tokio::spawn(app.session.run()),
    };
    let (socket, _) = timeout(LIMIT, server.listener.accept())
        .await
        .unwrap()
        .unwrap();
    let id = FriendId(1);
    app.effects
        .send(UiEffect::Friend(FriendIntent::Preview(
            id,
            MaskedInput::new(account.npub()),
        )))
        .await
        .unwrap();
    while !matches!(
        recv_command(&app.commands).await,
        UiCommand::Friend(FriendUpdate::Destinations(..))
    ) {}
    app.effects
        .send(UiEffect::Friend(FriendIntent::Search(id, vec![])))
        .await
        .unwrap();
    let (mut search, request) = timeout(LIMIT, server.request()).await.unwrap();
    assert_eq!(request[0], "REQ");
    // Independent discovery edits do not interrupt either live chat or
    // an already authorised submission to another destination.
    app.effects
        .send(UiEffect::EditNostr {
            revision: Default::default(),
            edit: crate::domain::nostr::NostrEdit::Add("ws://127.0.0.1:7777".into()),
        })
        .await
        .unwrap();
    while !matches!(
        recv_command(&app.commands).await,
        UiCommand::SettingsApplied { .. }
    ) {}
    app.effects
        .send(UiEffect::SendText {
            contact_id: grant.contact,
            body: "outbound".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        timeout(LIMIT, incoming.recv()).await.unwrap().unwrap().body,
        "outbound"
    );
    client
        .send_text(local, grant, "inbound")
        .await
        .unwrap()
        .wait()
        .await
        .unwrap();
    let mut delivered = false;
    let mut received = false;
    timeout(LIMIT, async {
        while !(delivered && received) {
            match recv_command(&app.commands).await {
                UiCommand::OutgoingSettled { delivery, .. } => {
                    assert_eq!(delivery, crate::tui::DeliveryState::Delivered);
                    delivered = true;
                }
                UiCommand::IncomingMessage { body, .. } => {
                    assert_eq!(body, "inbound");
                    received = true;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    timeout(LIMIT, session.shutdown()).await.unwrap().unwrap();
    assert!(!matches!(
        timeout(LIMIT, search.next()).await.unwrap(),
        Some(Ok(_))
    ));
    drop(socket);
    assert!(incoming.try_recv().is_err());
    bob.shutdown().await.unwrap();
    let mut app = Fixture::start(open(&home)).await;
    app.advance().await;
    assert!(app.session.profile.sending.is_empty());
    assert_eq!(app.view().publication.unwrap().targets[0].attempts, 1);
    app.close().await;
}

#[tokio::test(start_paused = true)]
async fn durable_retry_precedes_renewal_and_expiry_stops_wakeups() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (_server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    configure(&mut book, std::slice::from_ref(&relay));
    let review = book
        .review_publication(vec![relay], Retry::RetryTransient)
        .unwrap();
    let expiry = review.preview().devices.unwrap().expires_at;
    review.approve(&mut book).unwrap();
    drop(book.reserve_publication().unwrap());
    drop(book);
    let book = open(&home);
    let mut worker = ProfileSession::new(true);
    let status = book.status_at(Timestamp::now()).unwrap().unwrap();
    let due = status.targets[0].due.unwrap().as_secs();
    worker.schedule(Some(&status), None, Timestamp::from_secs(due - 1));
    let before = Instant::now();
    assert!(matches!(worker.next().await, Event::Wake));
    assert_eq!(before.elapsed(), Duration::from_secs(1));
    let final_day = Timestamp::from_secs(expiry - RENEWAL_WINDOW);
    let status = book.status_at(final_day).unwrap().unwrap();
    worker.schedule(Some(&status), None, final_day);
    assert_eq!(worker.wake, Some(Instant::now()));
    let expired = Timestamp::from_secs(expiry);
    worker.schedule(book.status_at(expired).unwrap().as_ref(), None, expired);
    assert!(worker.wake.is_none());
}

#[tokio::test]
async fn metadata_alone_resumes_exact_bytes_even_after_the_roster_window() {
    use nostr::event::{EventBuilder, FinalizeEvent};

    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    let relays = [relay];
    configure(&mut book, &relays);
    let now = Timestamp::from_secs(100);
    let (identity, mut repo) = account::bootstrap(PROFILE, &book.lock).unwrap();
    let event = EventBuilder::new(nostr::event::Kind::Metadata, "{}")
        .custom_created_at(now)
        .finalize(identity.authority.signer().unwrap())
        .unwrap();
    repo.approve_publication(
        book.current().unwrap(),
        Kind::Metadata,
        &serde_json::to_string(&event).unwrap(),
        &relays,
        true,
        now,
    )
    .unwrap();
    drop((repo, identity, book));

    let mut app = Fixture::start(open(&home)).await;
    assert!(app.session.profile.wake.is_some());
    assert!(app.view().publication.is_none());
    let (actual, ()) = timeout(LIMIT, async {
        tokio::join!(server.write(nostr::event::Kind::Metadata, true), async {
            app.advance().await;
            app.advance().await;
        })
    })
    .await
    .unwrap();
    assert_eq!(actual, event);
    assert_eq!(app.view().metadata.unwrap().coverage, Coverage::Complete);
    assert!(app.session.profile.wake.is_none());
    let book = &mut app.session.repository;
    assert!(book.reserve_publication().unwrap().is_empty());
    let approved = book.current().unwrap().clone();
    book.review_publication(relays.to_vec(), Retry::Once)
        .unwrap()
        .approve(book)
        .unwrap();
    drop(book.reserve_publication().unwrap());
    app.close().await;

    let mut app = Fixture::start(open(&home)).await;
    app.advance().await;
    assert!(app.session.profile.sending.is_empty());
    let book = &mut app.session.repository;
    assert_eq!(
        book.publication_status().unwrap().unwrap().targets[0].attempts,
        1
    );
    book.stop_publication(Kind::Roster).unwrap();
    assert_eq!(
        book.current()
            .unwrap()
            .discovery
            .publication(Kind::Metadata),
        approved.discovery.publication(Kind::Metadata)
    );
    configure(book, &[]);
    configure(book, &relays);
    app.close().await;
    let book = open(&home);
    let target = &book
        .current()
        .unwrap()
        .discovery
        .publication(Kind::Metadata)
        .unwrap()
        .targets[0];
    assert!(!target.enabled);
    assert_eq!(target.attempt, 1);
}

#[tokio::test]
async fn combined_review_discloses_reads_and_never_approves_a_subset() {
    use nostr::event::Kind::Metadata;

    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (a, first) = LocalRelay::start(account).await;
    let (b, second) = LocalRelay::start(account).await;
    let sources = vec![first.clone(), second.clone()];
    configure(&mut book, &sources);
    let mut app = Fixture::start(book).await;
    let id = PublishId(RequestId(1));
    let mut choice = devices(vec![first.clone()], Retry::Once);
    choice.name = Some((
        Alias::new("Bob".into()).unwrap(),
        PublicationTargets {
            relays: vec![first.clone()],
            retry: Retry::RetryTransient,
        },
    ));
    app.action(ReviewPublication(id, choice.clone(), sources.clone()));
    assert!(matches!(
        app.updates().last(),
        Some(Failed(_, SETTINGS_CHANGED))
    ));
    assert!(app.session.profile.checking.is_none());
    app.action(ReviewPublication(id, choice.clone(), vec![first.clone()]));
    timeout(LIMIT, async {
        tokio::join!(a.read(Metadata, None), app.advance());
    })
    .await
    .unwrap();
    assert!(
        matches!(app.updates().last(), Some(Failed(_, reason)) if reason.contains("two distinct"))
    );
    app.action(ConfirmPublication(id, devices(vec![first], Retry::Once)));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert!(app.view().publication.is_none());
    assert!(app.view().metadata.is_none());

    app.nostr(crate::domain::nostr::NostrEdit::Search {
        index: 1,
        enabled: true,
    })
    .await;
    let readers = choice.sources(&app.view().sources);
    assert_eq!(readers, sources.into_iter().rev().collect::<Vec<_>>());
    app.action(ReviewPublication(id, choice.clone(), readers));
    timeout(LIMIT, async {
        tokio::join!(
            a.read(Metadata, None),
            b.read(Metadata, None),
            app.advance()
        );
    })
    .await
    .unwrap();
    let Some(PublicationReady(_, preview)) = app.updates().pop() else {
        panic!("missing combined review")
    };
    assert_eq!(preview.choice, choice);
    assert_eq!(preview.metadata.unwrap().display_name, "Bob");
    assert_eq!(preview.devices.unwrap().active, 1);
    assert!(app.view().publication.is_none());
    assert!(app.view().metadata.is_none());

    // A changed target invalidates the entire reviewed pair.
    choice.devices.as_mut().unwrap().relays = vec![second];
    app.action(ConfirmPublication(id, choice));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert!(
        !app.session
            .repository
            .current()
            .unwrap()
            .discovery
            .has_publication()
    );
    app.close().await;
}

#[tokio::test]
async fn shared_destination_tracks_both_outcomes_and_independent_stop_after_restart() {
    use futures_util::SinkExt;
    use nostr::event::Kind::Metadata;
    use serde_json::json;
    use tokio_tungstenite::tungstenite::Message;

    for accepted in [Kind::Roster, Kind::Metadata] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let account = book.current().unwrap().local.account();
        let (a, first) = LocalRelay::start(account).await;
        let (b, second) = LocalRelay::start(account).await;
        let rows = vec![
            NostrRow::new(first.as_str(), RelaySource::User, true, true).unwrap(),
            NostrRow::new(second.as_str(), RelaySource::User, true, false).unwrap(),
        ];
        book.save_nostr_policy(NostrPolicy::new(1, rows).unwrap())
            .unwrap();
        let mut app = Fixture::start(book).await;
        let id = PublishId(RequestId(1));
        let mut choice = devices(vec![first.clone()], Retry::Once);
        choice.name = Some((
            Alias::new("Bob".into()).unwrap(),
            PublicationTargets {
                relays: vec![first.clone()],
                retry: Retry::RetryTransient,
            },
        ));
        app.action(ReviewPublication(id, choice.clone(), vec![first, second]));
        timeout(LIMIT, async {
            tokio::join!(
                a.read(Metadata, None),
                b.read(Metadata, None),
                app.advance()
            );
        })
        .await
        .unwrap();
        app.action(ConfirmPublication(id, choice));
        app.advance().await;
        assert!(matches!(app.updates().last(), Some(Approved(_))));
        app.action(Save(RequestId(2), Alias::new("Local only".into()).unwrap()));
        assert_eq!(
            app.view().metadata.unwrap().display_name.as_deref(),
            Some("Bob")
        );
        let approved = app.session.repository.current().unwrap().clone();
        app.close().await;
        let mut app = Fixture::start(open(&home)).await;
        app.advance().await;
        assert_eq!(app.session.profile.sending.len(), 2);
        let mut received = Vec::new();
        timeout(LIMIT, async {
            for _ in 0..2 {
                let (mut socket, msg) = a.request().await;
                assert_eq!(msg[0], "EVENT");
                let event: nostr::event::Event = serde_json::from_value(msg[1].clone()).unwrap();
                event.verify().unwrap();
                let kind = if event.kind == Metadata {
                    Kind::Metadata
                } else {
                    Kind::Roster
                };
                assert_eq!(
                    serde_json::to_string(&event).unwrap(),
                    approved.discovery.publication(kind).unwrap().event_json()
                );
                received.push(kind);
                socket
                    .send(Message::text(
                        json!(["OK", event.id, kind == accepted, ""]).to_string(),
                    ))
                    .await
                    .unwrap();
            }
            app.advance().await;
            app.advance().await;
        })
        .await
        .unwrap();
        assert_ne!(received[0], received[1]);
        let view = app.view();
        assert_eq!(
            view.metadata.unwrap().coverage == Coverage::Complete,
            accepted == Kind::Metadata
        );
        let roster = view.publication.unwrap();
        assert_eq!(
            roster.coverage == Coverage::Complete,
            accepted == Kind::Roster
        );
        app.action(Stop(RequestId(3), Kind::Metadata));
        app.close().await;
        let app = Fixture::start(open(&home)).await;
        assert!(app.view().metadata.is_none());
        assert_eq!(app.view().publication.unwrap(), roster);
        assert!(
            app.session
                .repository
                .current()
                .unwrap()
                .profiles
                .cached(account)
                .is_some()
        );
        app.close().await;
    }
}

#[tokio::test]
async fn name_preflight_rechecks_credentials_after_reads_and_can_be_cancelled() {
    use futures_util::SinkExt;
    use serde_json::json;
    use tokio_tungstenite::tungstenite::Message;

    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (a, first) = LocalRelay::start(account).await;
    let (b, second) = LocalRelay::start(account).await;
    let sources = vec![first, second];
    configure(&mut book, &sources);
    let mut app = Fixture::start(book).await;
    let id = PublishId(RequestId(1));
    let choice = PublicationChoice {
        name: Some((
            Alias::new("Bob".into()).unwrap(),
            PublicationTargets {
                relays: sources.clone(),
                retry: Retry::Once,
            },
        )),
        devices: None,
    };
    app.action(ReviewPublication(id, choice.clone(), sources));
    let identity = timeout(LIMIT, async {
        tokio::select! {
            _ = app.session.profile.next() => panic!("finished before receiving both responses"),
            lock = async {
                let (mut socket, request) = a.request().await;
                b.read(nostr::event::Kind::Metadata, None).await;
                let identity = hold_identity(&home);
                socket.send(Message::text(json!(["EOSE",request[1]]).to_string())).await.unwrap();
                identity
            } => lock,
        }
    })
    .await
    .unwrap();
    assert!(
        timeout(Duration::from_millis(100), app.session.profile.next())
            .await
            .is_err()
    );
    app.action(Cancel);
    drop(identity);
    app.action(ConfirmPublication(id, choice));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert!(app.view().metadata.is_none());
    assert!(app.session.profile.checking.is_none());
    app.close().await;
}
