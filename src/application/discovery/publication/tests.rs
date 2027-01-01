use super::*;
use crate::{
    application::{discovery::tests::LocalRelay, invitations},
    domain::{
        account_profile::Retry,
        nostr::{MAX_RELAYS, NostrEdit, NostrRow},
        relay::{IrohEdit, RelaySource},
    },
    invitation::{Change, KIND, request::Request, test_roster},
    network::identity::{peer_id_from_secret, restore_secret},
    storage::sqlite::Repository,
};
use std::time::Duration;
use tempfile::TempDir;

fn at(seconds: u64) -> Timestamp {
    Timestamp::from_secs(seconds)
}
fn start() -> Timestamp {
    at(100)
}

fn open(home: &TempDir) -> ContactBook {
    let lock = ProfileLock::acquire(home.path()).unwrap();
    ContactBook::open_locked(StorageProfile::DevFile, lock).unwrap()
}

fn configure(book: &mut ContactBook, relays: &[Relay]) {
    let rows = relays
        .iter()
        .map(|r| NostrRow::new(r.as_str(), RelaySource::User, false, true).unwrap())
        .collect();
    book.save_nostr_policy(NostrPolicy::new(1, rows).unwrap())
        .unwrap();
}

fn settings(book: &ContactBook) -> SettingsStore {
    book.lock
        .settings(book.profile)
        .unwrap()
        .adopt(book.lock.clone())
        .unwrap()
}

#[test]
fn mixed_settings_edits_preserve_revisions_order_and_disabled_state() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let directory = home.path().join("dev");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join("config.toml"),
        r#"version = 2
[network]
mode = "direct-only"
[network.iroh]
built_in_version = 43
relays = []
[network.nostr]
built_in_version = 27
relays = []
"#,
    )
    .unwrap();
    let mut store = settings(&book);
    let change = |book: &mut ContactBook, store: &mut SettingsStore, edit| {
        let next = store.settings().edit_nostr(edit).unwrap();
        let saved = book.save_session_nostr(store, next).unwrap();
        assert!(!saved.withdrawn);
        assert!(saved.file.unwrap().is_none());
    };
    change(&mut book, &mut store, NostrEdit::Add("wss://a.test".into()));
    assert!(
        store
            .settings()
            .edit_nostr(NostrEdit::Add("wss://A.test/".into()))
            .is_err()
    );
    for path in ["first", "second"] {
        let candidate = store
            .settings()
            .edit_iroh(IrohEdit::Add(format!("https://a.test/{path}")))
            .unwrap();
        store.save(candidate).unwrap();
    }
    assert!(
        store
            .settings()
            .edit_iroh(IrohEdit::Add("https://a.test/first".into()))
            .is_err()
    );
    let disabled = store
        .settings()
        .edit_iroh(IrohEdit::Enable {
            index: 1,
            enabled: false,
        })
        .unwrap();
    store.save(disabled).unwrap();
    for index in 1..MAX_RELAYS {
        change(
            &mut book,
            &mut store,
            NostrEdit::Add(format!("wss://relay{index}.test")),
        );
    }
    assert!(
        store
            .settings()
            .edit_nostr(NostrEdit::Add("wss://extra.test".into()))
            .is_err()
    );
    change(
        &mut book,
        &mut store,
        NostrEdit::Search {
            index: 1,
            enabled: true,
        },
    );
    change(
        &mut book,
        &mut store,
        NostrEdit::Publish {
            index: 2,
            enabled: true,
        },
    );
    let expected = store.settings().clone();
    drop((store, book));
    let book = open(&home);
    let store = settings(&book);
    let actual = store.settings();
    assert_eq!(actual, &expected);
    let rows = actual.nostr().rows();
    assert_eq!(actual.nostr().built_in_version, 27);
    assert!(
        rows.iter()
            .enumerate()
            .all(|(i, row)| row.source == RelaySource::User
                && row.search == (i == 1)
                && row.publish == (i == 2))
    );
    assert_eq!(rows[0].relay().as_str(), "wss://a.test/");
    assert_eq!(actual.relays()[0].url, "https://a.test/first");
    assert_eq!(actual.relays()[1].url, "https://a.test/second");
    assert!(!actual.relays()[1].enabled);
    assert!(
        actual
            .relays()
            .iter()
            .all(|row| row.source == RelaySource::User)
    );
    let doc: toml::Value =
        toml::from_str(&std::fs::read_to_string(store.config_path()).unwrap()).unwrap();
    assert_eq!(
        doc["network"]["iroh"]["built_in_version"].as_integer(),
        Some(43)
    );
    assert_eq!(doc["network"]["mode"].as_str(), Some("direct-only"));
}

#[test]
fn withdrawal_and_file_outcomes_match_reopened_decisions() {
    use crate::storage::settings::UncertainSettings;
    #[derive(Clone, Copy)]
    enum Fault {
        Restriction,
        Write,
        Retry,
        Uncertain,
    }
    for fault in [
        Fault::Restriction,
        Fault::Write,
        Fault::Retry,
        Fault::Uncertain,
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let relay = Relay::saved("wss://a.test").unwrap();
        approve(
            &mut book,
            std::slice::from_ref(&relay),
            Retry::RetryTransient,
        );
        let mut store = settings(&book);
        let next = store
            .settings()
            .edit_nostr(NostrEdit::Remove { index: 0 })
            .unwrap();
        match fault {
            Fault::Restriction => store.fail_restriction(),
            Fault::Write => store.fail_write_after(0),
            Fault::Retry => store.fail_parent_sync(1),
            Fault::Uncertain => store.fail_parent_sync(2),
        }
        let result = book.save_session_nostr(&mut store, next);
        if matches!(fault, Fault::Restriction) {
            assert!(matches!(result, Err(WriteFailure::Unchanged(_))));
        } else {
            let saved = result.unwrap();
            assert!(saved.withdrawn);
            match fault {
                Fault::Write => assert!(
                    saved
                        .file
                        .unwrap_err()
                        .root_cause()
                        .to_string()
                        .contains("injected")
                ),
                Fault::Retry => assert!(saved.file.unwrap().is_some()),
                Fault::Uncertain => assert!(saved.file.unwrap_err().is::<UncertainSettings>()),
                Fault::Restriction => unreachable!(),
            }
        }
        drop((store, book));
        let book = open(&home);
        let publication = book
            .current()
            .unwrap()
            .discovery
            .publication(Kind::Roster)
            .unwrap();
        assert_eq!(
            publication.targets[0].enabled,
            matches!(fault, Fault::Restriction)
        );
        assert_eq!(
            settings(&book).settings().nostr().can_publish(&relay),
            matches!(fault, Fault::Restriction | Fault::Write)
        );
    }
}

fn approve(book: &mut ContactBook, relays: &[Relay], retry: Retry) -> String {
    configure(book, relays);
    let review = book.review_at(relays.to_vec(), retry, start()).unwrap();
    let event = review.signed_event();
    review.approve_at(book, start()).unwrap();
    event
}

fn reserve(book: &mut ContactBook, now: Timestamp) -> Submission {
    let mut work = book.reserve_at(now).unwrap();
    assert_eq!(work.len(), 1);
    work.pop().unwrap()
}

#[tokio::test]
async fn re_enabling_a_manually_disabled_target_never_revives_consent() {
    for inspect_first in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let (_, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
        let relays = [relay];
        approve(&mut book, &relays, Retry::RetryTransient);
        let path = home.path().join("dev/config.toml");
        drop(book);
        let mut config: toml::Value =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        config["network"]["nostr"]["relays"][0]["publish"] = false.into();
        std::fs::write(path, toml::to_string(&config).unwrap()).unwrap();
        let mut book = open(&home);
        if inspect_first {
            assert!(!book.publication_status().unwrap().unwrap().targets[0].enabled);
        }
        configure(&mut book, &relays);
        drop(book);
        let mut book = open(&home);
        assert!(book.reserve_at(start()).unwrap().is_empty());
        assert!(!book.status_at(start()).unwrap().unwrap().targets[0].enabled);
    }
}

#[tokio::test]
async fn damaged_settings_block_publication_but_allow_offline_acceptance_and_opt_out() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    approve(&mut book, &[relay], Retry::RetryTransient);
    let (_, receipt) = exchange(&server, reserve(&mut book, start()), true).await;
    book.record_at(receipt, start()).unwrap();
    drop(book);
    let path = home.path().join("dev/config.toml");
    std::fs::write(&path, "version = ").unwrap();
    let mut book = open(&home);
    assert!(book.reserve_at(at(120)).is_err());
    let peer = iroh::SecretKey::generate();
    let event = test_roster(
        &nostr::key::Keys::generate(),
        &[&peer],
        &[],
        Timestamp::now().as_secs(),
    );
    invitations::approve(&mut book, event, None).unwrap();
    book.stop_publication(Kind::Roster).unwrap();
    drop(book);
    let mut book = open(&home);
    assert!(book.publication_status().unwrap().is_none());
    assert!(book.owner(&peer_id_from_secret(&peer)).unwrap().is_some());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "version = ");
}

#[tokio::test]
async fn removing_one_destination_preserves_other_submissions_and_receipts() {
    for (include_removed, accept) in [(true, true), (false, false)] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let account = book.current().unwrap().local.account();
        let (server, a) = LocalRelay::start(account).await;
        let (_other, b) = LocalRelay::start(account).await;
        let (third, c) = LocalRelay::start(account).await;
        let relays = [a.clone(), c.clone(), b];
        configure(&mut book, &relays);
        let selected = if include_removed {
            &relays[..]
        } else {
            &relays[..2]
        };
        book.review_at(selected.to_vec(), Retry::RetryTransient, start())
            .unwrap()
            .approve_at(&mut book, start())
            .unwrap();
        let mut work = book.reserve_at(start()).unwrap();
        let item = work.swap_remove(work.iter().position(|row| row.relay() == &a).unwrap());
        let (_, receipt) = exchange(&server, item, accept).await;
        configure(&mut book, &relays[..2]);
        assert_eq!(book.record_at(receipt, start()).is_ok(), accept);
        let item = work.swap_remove(work.iter().position(|row| row.relay() == &c).unwrap());
        let (_, receipt) = exchange(&third, item, true).await;
        book.record_at(receipt, start()).unwrap();
        if include_removed {
            assert!(work.pop().unwrap().send_at(start).await.is_err());
        }
        drop(book);
        let mut book = open(&home);
        let status = book.status_at(at(140)).unwrap().unwrap();
        let retained = status.targets.iter().find(|row| row.relay == a).unwrap();
        assert_eq!(
            retained.outcome,
            if accept {
                Outcome::Accepted
            } else {
                Outcome::Failed
            }
        );
        assert!(book.reserve_at(at(140)).unwrap().is_empty());
    }
}

#[tokio::test]
async fn corrupt_enabled_flag_or_consumed_budget_stops_reopen() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (_, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    approve(&mut book, &[relay], Retry::RetryTransient);
    drop(reserve(&mut book, start()));
    drop(reserve(&mut book, at(105)));
    configure(&mut book, &[]);
    drop(book);
    let path = home.path().join("rathole.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("UPDATE publication_targets SET enabled=1", [])
        .unwrap();
    assert!(Repository::open(&path).is_err());
    db.execute("UPDATE publication_targets SET enabled=0,attempt=1", [])
        .unwrap();
    assert!(Repository::open(&path).is_err());
}

async fn exchange(server: &LocalRelay, item: Submission, accept: bool) -> (String, Receipt) {
    tokio::time::timeout(Duration::from_secs(5), async {
        let (event, receipt) = tokio::join!(server.write(KIND, accept), item.send_at(start));
        (serde_json::to_string(&event).unwrap(), receipt.unwrap())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn same_bytes_partial_ack_terminal_refusal_and_ack_scope_survive_restart() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (a, first) = LocalRelay::start(account).await;
    let (b, second) = LocalRelay::start(account).await;
    let approved = approve(&mut book, &[first.clone(), second], Retry::RetryTransient);
    let mut items = book.reserve_at(start()).unwrap();
    assert_eq!(items.len(), 2);
    let item = items.swap_remove(items.iter().position(|row| row.relay() == &first).unwrap());
    let ((one, ok), (two, no)) = tokio::join!(
        exchange(&a, item, true),
        exchange(&b, items.pop().unwrap(), false)
    );
    assert_eq!(one, approved);
    assert_eq!(two, approved);
    let preview = book.review_at(vec![first], Retry::Once, start()).unwrap();
    assert_eq!(preview.signed_event(), approved);
    drop(preview);
    book.record_at(ok, start()).unwrap();
    assert!(book.record_at(no, start()).is_err());
    drop(book);
    let mut book = open(&home);
    let status = book.status_at(start()).unwrap().unwrap();
    assert_eq!(status.coverage, Coverage::Partial);
    assert!(status.targets.iter().all(|row| row.due.is_none()));
    assert!(book.reserve_at(at(150)).unwrap().is_empty());
    drop(book);
    let path = home.path().join("rathole.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("UPDATE publication_targets SET outcome='accepted',acknowledgement=(SELECT acknowledgement FROM publication_targets WHERE outcome='accepted') WHERE outcome='failed'",[]).unwrap();
    assert!(Repository::open(&path).is_err());
}

#[tokio::test]
async fn disconnected_relay_consumes_one_attempt_per_deadline_including_interruption() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    approve(&mut book, &[relay], Retry::RetryTransient);
    let item = reserve(&mut book, start());
    assert!(book.reserve_at(at(110)).is_err());
    let (_, receipt) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(async { drop(server.request().await) }, item.send_at(start))
    })
    .await
    .unwrap();
    assert!(book.record_at(receipt.unwrap(), at(103)).is_err());
    drop(book);
    let mut book = open(&home);
    assert!(book.reserve_at(at(107)).unwrap().is_empty());
    drop(reserve(&mut book, at(108)));
    drop(book);
    let mut book = open(&home);
    assert!(book.reserve_at(at(137)).unwrap().is_empty());
    drop(reserve(&mut book, at(138)));
    drop(book);
    let mut book = open(&home);
    assert!(book.reserve_at(at(240)).unwrap().is_empty());
    let status = book.status_at(at(240)).unwrap().unwrap();
    assert_eq!(status.coverage, Coverage::Unconfirmed);
    assert_eq!(status.targets[0].attempts, 3);
}

#[tokio::test]
async fn opt_out_deselection_and_expiry_prevent_dispatch_without_granting_new_consent() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    let relays = [relay];
    approve(&mut book, &relays, Retry::RetryTransient);
    let item = reserve(&mut book, start());
    configure(&mut book, &[]);
    configure(&mut book, &relays);
    assert!(item.send_at(start).await.is_err());
    drop(book);
    let mut book = open(&home);
    assert!(book.reserve_at(at(105)).unwrap().is_empty());
    approve(&mut book, &relays, Retry::Once);
    let item = reserve(&mut book, start());
    book.stop_publication(Kind::Roster).unwrap();
    assert!(item.send_at(start).await.is_err());
    assert!(book.reserve_at(at(105)).unwrap().is_empty());
    let proof = approve(&mut book, &relays, Retry::Once);
    let expires = VerifiedInvitation::parse(&proof).unwrap().expires_at();
    drop(book);
    let mut book = open(&home);
    assert_eq!(
        book.status_at(at(expires - 86_400))
            .unwrap()
            .unwrap()
            .renewal,
        Renewal::Due
    );
    assert_eq!(
        book.status_at(at(expires)).unwrap().unwrap().renewal,
        Renewal::Expired
    );
    assert!(book.reserve_at(at(expires)).unwrap().is_empty());
    assert!(
        tokio::time::timeout(Duration::from_millis(25), server.listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn late_ack_cannot_confirm_new_consent_or_withdrawn_roster() {
    let home = tempfile::tempdir().unwrap();
    let lock = ProfileLock::acquire(home.path()).unwrap();
    let (identity, repository) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    let device = iroh::SecretKey::generate();
    let request = Request::create(identity.account_id, &device).unwrap();
    let request = Request::read(request.as_bytes(), &peer_id_from_secret(&device)).unwrap();
    let (server, relay) = LocalRelay::start(identity.account_id).await;
    let (other, second) = LocalRelay::start(identity.account_id).await;
    invitations::issue(repository, identity, Change::Approve(request), start()).unwrap();
    drop(lock);
    let mut book = open(&home);
    assert!(book.status_at(start()).unwrap().is_none());
    let relays = [relay.clone(), second];
    approve(&mut book, &relays, Retry::RetryTransient);
    let mut work = book.reserve_at(start()).unwrap();
    let item = work.swap_remove(work.iter().position(|row| row.relay() == &relay).unwrap());
    drop(work);
    let (_, late) = exchange(&server, item, true).await;
    let prior = late.reservation.clone();
    approve(&mut book, &relays, Retry::RetryTransient);
    drop(book.reserve_at(start()).unwrap());
    assert!(book.record_at(late, start()).is_err());
    let mut db = account::reopen(&book.lock).unwrap();
    assert!(
        db.finish_attempt(book.current().unwrap(), &prior, Outcome::Accepted, start())
            .is_err()
    );
    drop(db);
    drop(book);
    let lock = ProfileLock::acquire(home.path()).unwrap();
    let (identity, repository) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
    let withdrawn = invitations::issue(
        repository,
        identity,
        Change::Revoke(peer_id_from_secret(&device)),
        at(101),
    )
    .unwrap();
    assert_eq!(withdrawn.revoked().len(), 1);
    drop(lock);
    let mut book = open(&home);
    assert!(book.reserve_at(at(150)).unwrap().is_empty());
    assert!(book.status_at(at(150)).unwrap().is_none());
    assert!(
        tokio::time::timeout(Duration::from_millis(25), other.listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn matching_ok_requires_a_committed_write_and_owner_authority() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    approve(&mut book, &[relay], Retry::Once);
    let (_, receipt) = exchange(&server, reserve(&mut book, start()), true).await;
    let path = home.path().join("rathole.db");
    let mut db = rusqlite::Connection::open(&path).unwrap();
    let read = db.transaction().unwrap();
    read.query_row("SELECT * FROM publication", [], |_| Ok(()))
        .unwrap();
    assert!(book.record_at(receipt, start()).is_err());
    read.commit().unwrap();
    drop(book);
    let mut book = open(&home);
    assert_eq!(
        book.status_at(start()).unwrap().unwrap().coverage,
        Coverage::Unconfirmed
    );
    assert!(book.reserve_at(at(150)).unwrap().is_empty());
    let (identity, _) = account::bootstrap(book.profile, &book.lock).unwrap();
    let primary = iroh::SecretKey::generate();
    let device = restore_secret(identity.device.as_ref()).unwrap();
    let event = test_roster(
        &nostr::key::Keys::generate(),
        &[&primary, &device],
        &[],
        100,
    )
    .into_verified(start())
    .unwrap();
    db.execute(
        "UPDATE local SET account=?1,role='linked',proof=?2",
        rusqlite::params![event.account().npub(), event.json()],
    )
    .unwrap();
    assert!(Repository::open(&path).is_err());
    assert!(book.reserve_at(at(150)).is_err());
}

#[tokio::test]
async fn expired_or_superseded_review_does_not_authorise_a_send() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (_server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    configure(&mut book, std::slice::from_ref(&relay));
    let review = book
        .review_at(vec![relay.clone()], Retry::Once, start())
        .unwrap();
    let expiry = review.preview().devices.unwrap().expires_at;
    assert!(review.approve_at(&mut book, at(expiry)).is_err());
    let old = book
        .review_at(vec![relay.clone()], Retry::Once, start())
        .unwrap();
    let newer = book.review_at(vec![relay], Retry::Once, at(101)).unwrap();
    assert_ne!(old.signed_event(), newer.signed_event());
    assert!(old.approve_at(&mut book, at(101)).is_err());
    assert!(book.status_at(at(101)).unwrap().is_none());
}

#[tokio::test]
async fn stale_review_cannot_replace_newer_consent_and_retry_can_finish_after_restart() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    let relays = vec![relay];
    configure(&mut book, &relays);
    let stale = book
        .review_at(relays.clone(), Retry::Once, start())
        .unwrap();
    let approved = approve(&mut book, &relays, Retry::RetryTransient);
    assert!(stale.approve_at(&mut book, start()).is_err());
    drop(reserve(&mut book, start()));
    drop(book);
    let mut book = open(&home);
    let item = reserve(&mut book, at(105));
    let (event, receipt) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server.write(KIND, true), item.send_at(|| at(105)))
    })
    .await
    .unwrap();
    assert_eq!(serde_json::to_string(&event).unwrap(), approved);
    book.record_at(receipt.unwrap(), at(105)).unwrap();
    drop(book);
    let mut book = open(&home);
    assert_eq!(
        book.status_at(at(140)).unwrap().unwrap().coverage,
        Coverage::Complete
    );
    assert!(book.reserve_at(at(140)).unwrap().is_empty());
}

#[tokio::test]
async fn opt_out_during_handshake_cancels_the_detached_exchange() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    approve(&mut book, &[relay], Retry::RetryTransient);
    let item = reserve(&mut book, start());
    let mut send = std::pin::pin!(item.send_at(start));
    let (stream, _) = tokio::select! {
        result = server.listener.accept() => result.unwrap(),
        _ = &mut send => panic!("submission finished before handshake"),
        _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("did not connect"),
    };
    book.stop_publication(Kind::Roster).unwrap();
    let error = tokio::time::timeout(Duration::from_secs(1), send)
        .await
        .unwrap()
        .err()
        .unwrap();
    assert!(error.to_string().contains("cancelled"));
    drop(stream);
    assert!(book.status_at(start()).unwrap().is_none());
}

#[tokio::test]
async fn linked_profile_cannot_review_or_publish() {
    let home = tempfile::tempdir().unwrap();
    let lock = ProfileLock::acquire(home.path()).unwrap();
    let profile = StorageProfile::DevFile;
    let (identity, _) = account::bootstrap(profile, &lock).unwrap();
    let device = restore_secret(identity.device.as_ref()).unwrap();
    let primary = iroh::SecretKey::generate();
    let owner = nostr::key::Keys::generate();
    let event = test_roster(
        &owner,
        &[&primary, &device],
        &[],
        Timestamp::now().as_secs(),
    );
    let account = crate::domain::identity::AccountId::from_public_key(owner.public_key()).unwrap();
    account::request(profile, &lock, account).unwrap();
    account::link(profile, &lock, event).unwrap();
    drop(lock);
    let mut book = open(&home);
    let (_server, relay) = LocalRelay::start(account).await;
    let relays = vec![relay];
    configure(&mut book, &relays);
    let error = book.review_publication(relays, Retry::Once).err().unwrap();
    assert!(error.to_string().contains("linked devices"));
    assert!(book.reserve_publication().unwrap().is_empty());
}

#[tokio::test]
async fn failed_stop_holds_only_that_kind_until_verified_withdrawal() {
    use crate::domain::account_profile::PublicationTargets;
    use nostr::event::{EventBuilder, FinalizeEvent};
    for stopped in [Kind::Roster, Kind::Metadata] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let relay = Relay::saved("wss://relay.example/").unwrap();
        approve(
            &mut book,
            std::slice::from_ref(&relay),
            Retry::RetryTransient,
        );
        let (identity, _) = account::bootstrap(book.profile, &book.lock).unwrap();
        let event = EventBuilder::new(nostr::event::Kind::Metadata, r#"{"display_name":"Bob"}"#)
            .custom_created_at(start())
            .finalize(identity.authority.signer().unwrap())
            .unwrap();
        let profile =
            Metadata::parse(identity.account_id, &serde_json::to_string(&event).unwrap()).unwrap();
        let targets = PublicationTargets {
            relays: vec![relay],
            retry: Retry::RetryTransient,
        };
        book.offline(|db, snapshot| {
            db.approve_review(snapshot, None, Some((&profile, &targets)), start())
        })
        .unwrap();
        let initial = book.reserve_at(start()).unwrap();
        assert_eq!(initial.len(), 2);
        drop(initial);
        let blocker = rusqlite::Connection::open(home.path().join("rathole.db")).unwrap();
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(book.stop_publication(stopped).is_err());
        blocker.execute_batch("ROLLBACK").unwrap();
        assert!(
            book.current()
                .unwrap()
                .discovery
                .publication(stopped)
                .is_some()
        );
        let retry = book.reserve_at(at(105)).unwrap();
        assert_eq!(retry.len(), 1);
        assert_ne!(retry[0].reservation.kind(), stopped);
        assert!(book.failed_stops.contains(&stopped));
        book.stop_publication(stopped).unwrap();
        assert!(book.failed_stops.is_empty());
        assert!(
            book.current()
                .unwrap()
                .discovery
                .publication(stopped)
                .is_none()
        );
    }
}

#[test]
fn clock_rollback_keeps_roster_visible_and_stoppable_without_dispatch() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    approve(
        &mut book,
        &[Relay::saved("wss://relay.example/").unwrap()],
        Retry::Once,
    );
    let status = book.status_at(at(99)).unwrap().unwrap();
    assert_eq!(status.renewal, Renewal::ClockBehind);
    assert!(status.targets[0].due.is_none());
    assert!(book.reserve_at(at(99)).unwrap().is_empty());
    book.stop_publication(Kind::Roster).unwrap();
    assert!(book.status_at(start()).unwrap().is_none());
}

#[tokio::test]
async fn metadata_retry_pins_bytes_across_local_edits_and_stops_on_newer_evidence() {
    use crate::domain::{account_profile::PublicationTargets, contact::Alias};
    use nostr::event::{EventBuilder, FinalizeEvent, Kind::Metadata as Profile};

    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (server, relay) = LocalRelay::start(account).await;
    let targets = PublicationTargets {
        relays: vec![relay],
        retry: Retry::RetryTransient,
    };
    configure(&mut book, &targets.relays);
    let (identity, _) = account::bootstrap(book.profile, &book.lock).unwrap();
    let signed = |time| {
        let event = EventBuilder::new(Profile, r#"{"name":"bob","display_name":"Bob"}"#)
            .custom_created_at(time)
            .finalize(identity.authority.signer().unwrap())
            .unwrap();
        serde_json::to_string(&event).unwrap()
    };
    let approved = signed(start());
    let replacement = Evidence::parse(account, &signed(at(106))).unwrap();
    let profile = Metadata::parse(account, &approved).unwrap();
    book.offline(|db, snapshot| {
        db.approve_review(snapshot, None, Some((&profile, &targets)), start())
    })
    .unwrap();
    drop(identity);
    let item = reserve(&mut book, start());
    let (_, failed) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(async { drop(server.request().await) }, item.send_at(start))
    })
    .await
    .unwrap();
    assert!(book.record_at(failed.unwrap(), start()).is_err());
    book.offline(|db, snapshot| db.set_display_name(snapshot, Alias::new("Private".into())?))
        .unwrap();
    drop(book);

    let mut book = open(&home);
    assert!(book.reserve_at(at(104)).unwrap().is_empty());
    let item = reserve(&mut book, at(105));
    let (wire, receipt) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server.write(Profile, true), item.send_at(|| at(105)))
    })
    .await
    .unwrap();
    assert_eq!(serde_json::to_string(&wire).unwrap(), approved);
    book.offline(|db, snapshot| db.remember(snapshot, account, &[replacement]))
        .unwrap();
    assert!(book.record_at(receipt.unwrap(), at(106)).is_err());
    drop(book);
    let mut book = open(&home);
    assert!(book.metadata_status().unwrap().is_none());
    assert!(book.reserve_at(at(140)).unwrap().is_empty());
}

#[tokio::test]
async fn unsafe_signed_successor_cancels_pending_submission_and_withdraws_before_restart() {
    use crate::domain::{
        account_profile::{PublicationChoice, PublicationTargets},
        contact::Alias,
    };
    use nostr::event::{EventBuilder, FinalizeEvent, Kind::Metadata as Profile, Tag};

    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (server, relay) = LocalRelay::start(account).await;
    let targets = PublicationTargets {
        relays: vec![relay],
        retry: Retry::RetryTransient,
    };
    configure(&mut book, &targets.relays);
    let (identity, _) = account::bootstrap(book.profile, &book.lock).unwrap();
    let signer = identity.authority.signer().unwrap();
    let approved = EventBuilder::new(Profile, r#"{"name":"bob","display_name":"Bob"}"#)
        .custom_created_at(start())
        .finalize(signer)
        .unwrap();
    let unsafe_profile = EventBuilder::new(Profile, "{}")
        .tag(Tag::identifier("nsec1blocked"))
        .custom_created_at(at(101))
        .finalize(signer)
        .unwrap();
    drop(identity);
    let profile = Metadata::parse(account, &serde_json::to_string(&approved).unwrap()).unwrap();
    book.offline(|db, snapshot| {
        db.approve_review(snapshot, None, Some((&profile, &targets)), start())
    })
    .unwrap();
    let pending = reserve(&mut book, start());
    let choice = PublicationChoice {
        name: Some((Alias::new("Bob".into()).unwrap(), targets.clone())),
        devices: None,
    };
    let request = review::OwnerRequest::Prepare(choice, targets.relays);
    let (checked, ()) = tokio::join!(
        request.check(&book),
        server.read(Profile, Some(&unsafe_profile))
    );
    let error = checked.unwrap().commit(&mut book).err().unwrap();
    assert_eq!(error.to_string(), "Unsafe signed profile content.");
    assert!(pending.cancel.borrow().has_changed());
    assert!(pending.send().await.is_err());
    drop(book);
    let mut book = open(&home);
    assert!(book.metadata_status().unwrap().is_none());
    assert!(book.reserve_at(at(140)).unwrap().is_empty());
    let snapshot = book.current().unwrap();
    assert!(snapshot.discovery.evidence.history.is_empty());
    assert_eq!(
        snapshot.profiles.cached(account).unwrap().metadata(),
        &profile
    );
}
