use super::*;
use crate::domain::{
    friend::{LookupMode, NameQuery},
    nostr::NostrEdit,
    profile::PublicIdFormat,
};
use futures_util::SinkExt;
use nostr::event::Event;
use tokio_tungstenite::tungstenite::Message;

fn input(id: FriendId, value: &str) -> Intent {
    Intent::Preview(id, MaskedInput::new(value.into()))
}

pub(super) async fn reply(server: &LocalRelay, text: &str, events: &[&Event]) {
    let (mut socket, req) = server.request().await;
    assert_eq!(req[2], json!({"kinds":[0], "search":text, "limit":20}));
    for event in events {
        socket
            .send(Message::text(json!(["EVENT", req[1], event]).to_string()))
            .await
            .unwrap();
    }
    socket
        .send(Message::text(json!(["EOSE", req[1]]).to_string()))
        .await
        .unwrap();
}

#[tokio::test]
async fn merged_unicode_matches_respect_local_history_and_the_global_limit() {
    let home = tempfile::tempdir().unwrap();
    // The stale result sorts first, so truncation cannot conceal a missing
    // check against retained evidence.
    let mut authors: Vec<_> = (0..23).map(|_| Keys::generate()).collect();
    authors.sort_by_key(Keys::public_key);
    let keys = authors.remove(0);
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (mut book, a, first) = setup(&home, key).await;
    let (b, second) = LocalRelay::start(key).await;
    let rows = [&first, &second]
        .into_iter()
        .map(|r| NostrRow::new(r.as_str(), RelaySource::User, true, false).unwrap())
        .collect();
    book.save_nostr_policy(NostrPolicy::new(1, rows).unwrap())
        .unwrap();
    let sign = |author: &Keys, at, name| {
        EventBuilder::new(Kind::Metadata, json!({"display_name":name}).to_string())
            .custom_created_at(Timestamp::from_secs(at))
            .finalize(author)
            .unwrap()
    };
    let prior = sign(&keys, 100, "Алиса");
    let newer = sign(&keys, 101, "Renamed");
    let proof = crate::network::discovery::evidence::Evidence::parse(
        key,
        &serde_json::to_string(&newer).unwrap(),
    )
    .unwrap();
    book.offline(|db, s| db.remember(s, key, &[proof])).unwrap();
    let mut app = Fixture::start(book).await;
    let matches: Vec<_> = authors
        .iter()
        .map(|author| sign(author, 123, "Алиса"))
        .collect();
    let events: Vec<_> = matches.iter().collect();
    let mut left = events[..12].to_vec();
    left.push(&prior);
    let right = &events[10..];
    let text = "ЛИС";
    let expected = authors.iter().map(Keys::public_key);
    let id = FriendId(1);
    app.friend(input(id, text)).await;
    assert!(matches!(app.result(), Update::Indexes(..)));
    app.friend(Intent::SearchNames(id, vec![first, second]))
        .await;
    timeout(LIMIT, async {
        tokio::join!(
            app.collect(),
            reply(&a, text, &left),
            reply(&b, text, right)
        )
    })
    .await
    .unwrap();
    let Update::Candidates(_, rows, _) = app.result() else {
        panic!("missing matches")
    };
    assert_eq!(rows.len(), 20);
    for (row, public) in rows.iter().zip(expected) {
        assert_eq!(row.account, AccountId::from_public_key(public).unwrap());
    }
    app.friend(Intent::SelectCandidate(id, key)).await;
    assert!(matches!(app.result(), Update::Failed(..)));
    app.close().await;
}

#[tokio::test]
async fn unicode_simple_folding_keeps_metacharacters_literal() {
    let home = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let key = AccountId::from_public_key(keys.public_key()).unwrap();
    let (book, server, relay) = setup(&home, key).await;
    let mut app = Fixture::start(book).await;
    let signed = |keys: &Keys, name: &str| {
        EventBuilder::new(Kind::Metadata, json!({"name":name}).to_string())
            .finalize(keys)
            .unwrap()
    };
    let matches = signed(&keys, "ΟΣ.");
    let unrelated = signed(&Keys::generate(), "Οσx");
    let events = [&matches, &unrelated];
    let id = FriendId(1);
    let text = "Σ.";
    app.friend(input(id, text)).await;
    assert!(matches!(app.result(), Update::Indexes(..)));
    app.friend(Intent::SearchNames(id, vec![relay])).await;
    timeout(LIMIT, async {
        tokio::join!(app.collect(), reply(&server, text, &events))
    })
    .await
    .unwrap();
    assert!(
        matches!(app.result(), Update::Candidates(_,rows,_) if rows.len()==1 && rows[0].account == key)
    );
    app.close().await;
}

#[tokio::test]
async fn offline_previews_keep_the_input_format_when_all_hints_are_filtered() {
    use nostr::nips::nip19::{Nip19Profile, ToBech32};
    let home = tempfile::tempdir().unwrap();
    let public = Keys::generate().public_key();
    let key = AccountId::from_public_key(public).unwrap();
    let (mut book, server, local) = setup(&home, key).await;
    let saved = Relay::saved("wss://saved.example.org/").unwrap();
    let rows = [&local, &saved]
        .into_iter()
        .map(|r| NostrRow::new(r.as_str(), RelaySource::User, true, false).unwrap())
        .collect();
    book.save_nostr_policy(NostrPolicy::new(1, rows).unwrap())
        .unwrap();
    let with_hint = PublicProfile::selected(key, &[RelayHint::parse(saved.as_str()).unwrap()])
        .unwrap()
        .encode()
        .unwrap();
    let bare_profile = Nip19Profile::new(public, []).to_bech32().unwrap();
    let configured = [local, saved];
    let mut app = Fixture::start(book).await;
    let original = app.session.repository.current().unwrap().clone();
    for (number, text, mode) in [
        (1, key.npub(), LookupMode::Direct(PublicIdFormat::Npub)),
        (
            2,
            bare_profile,
            LookupMode::Direct(PublicIdFormat::Nprofile),
        ),
        (3, with_hint, LookupMode::Direct(PublicIdFormat::Nprofile)),
        (4, "amy@example.org".into(), LookupMode::Address),
    ] {
        let id = FriendId(number);
        app.friend(input(id, &text)).await;
        let Update::Destinations(request, view) = app.result() else {
            panic!("missing direct preview")
        };
        assert_eq!(request, id);
        assert_eq!(view.mode, mode);
        assert_eq!(view.account, (mode != LookupMode::Address).then_some(key));
        assert_eq!(view.name, (mode == LookupMode::Address).then_some(text));
        assert_eq!(view.configured, configured);
        assert!(view.hints.is_empty());
        assert!(!app.session.friend.reading_profile());
        app.friend(Intent::Cancel(id)).await;
    }
    let id = FriendId(5);
    app.friend(input(id, "Amy")).await;
    let Update::Indexes(_, query, options) = app.result() else {
        panic!("missing name preview")
    };
    assert_eq!(query.as_str(), "Amy");
    assert_eq!(&options[1..], configured);
    assert!(options[0].is_hint());
    assert!(!app.session.friend.reading_profile());
    app.friend(Intent::Cancel(id)).await;
    assert_eq!(app.session.repository.current().unwrap(), &original);
    assert!(
        timeout(Duration::from_millis(40), server.listener.accept())
            .await
            .is_err()
    );
    app.close().await;
}

#[tokio::test]
async fn unsafe_friend_input_never_reaches_a_search_preview_or_network() {
    let home = tempfile::tempdir().unwrap();
    let peer = iroh::SecretKey::generate().public();
    let key = AccountId::from_public_key(Keys::generate().public_key()).unwrap();
    let (book, server, _) = setup(&home, key).await;
    let mut app = Fixture::start(book).await;
    let endpoint = data_encoding::BASE32_NOPAD
        .encode(peer.as_bytes())
        .to_lowercase();
    for (number, value) in [
        "Боб.NSec1test",
        "nCRYPTsec1test@example.org",
        "npub1bad",
        "nprofile",
        "Alice NPUB1bad",
        "alice@@test",
        "amy@localhost",
        "Amy＠example.org",
        "nostr:note1bad",
        "a\u{202e}b",
        "a\nBob",
        &peer.to_string(),
        &endpoint,
        &format!("Bob{endpoint}Alice"),
        &format!("A!{}.", key.hex()),
        &format!("{}@example.org", key.hex()),
        &"Б".repeat(65),
    ]
    .into_iter()
    .enumerate()
    {
        let id = FriendId(number.try_into().unwrap());
        app.friend(input(id, value)).await;
        let answer = app.result();
        assert!(matches!(answer, Update::Failed(..)));
        assert!(!format!("{answer:?}").contains(value));
        assert!(!app.session.friend.busy());
    }
    for (number, text) in [(100, "Bob"), (101, "Алиса")] {
        let id = FriendId(number);
        app.friend(input(id, text)).await;
        let answer = app.result();
        assert!(!format!("{answer:?}").contains(text));
        assert!(matches!(answer, Update::Indexes(_,query,_) if query.as_str()==text));
        app.friend(Intent::Cancel(id)).await;
    }
    assert!(
        timeout(Duration::from_millis(40), server.listener.accept())
            .await
            .is_err()
    );
    app.close().await;
}

#[tokio::test]
async fn disabled_index_cannot_be_reintroduced_by_a_stale_or_forged_selection() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    configure(&mut book, &[]);
    let mut app = Fixture::start(book).await;
    let id = FriendId(1);
    app.friend(input(id, "Bob")).await;
    let Update::Indexes(_, _, choices) = app.result() else {
        panic!("missing optional index")
    };
    assert_eq!(choices.len(), 1);
    assert!(choices[0].is_hint());
    let url = choices[0].as_str();
    let commands = app.nostr(NostrEdit::Add(url.to_owned())).await;
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, UiCommand::Friend(Update::Failed(request, _, _)) if *request==id))
    );
    app.friend(Intent::SearchNames(id, choices.clone())).await;
    assert!(matches!(app.result(), Update::Failed(..)));
    app.friend(input(FriendId(2), "Bob")).await;
    assert_eq!(app.result(), Update::NoIndexes(FriendId(2)));
    assert!(!app.session.friend.busy());
    app.nostr(NostrEdit::Search {
        index: 0,
        enabled: true,
    })
    .await;
    let id = FriendId(3);
    app.friend(input(id, "Bob")).await;
    assert!(
        matches!(app.result(),Update::Indexes(_,_,offered) if offered.len()==1 && !offered[0].is_hint())
    );
    app.friend(Intent::SearchNames(id, choices)).await;
    assert!(matches!(app.result(), Update::Failed(..)));
    app.close().await;
}

#[tokio::test]
async fn empty_or_unsupported_indexes_leave_the_direct_route_idle_until_confirmed() {
    let home = tempfile::tempdir().unwrap();
    let key = AccountId::from_public_key(Keys::generate().public_key()).unwrap();
    let (book, server, relay) = setup(&home, key).await;
    let mut app = Fixture::start(book).await;
    let before = app.session.repository.current().unwrap().clone();
    for (number, supported) in [(1, true), (2, false)] {
        let id = FriendId(number);
        app.friend(input(id, "Bob")).await;
        assert!(matches!(app.result(), Update::Indexes(..)));
        app.friend(Intent::SearchNames(id, vec![relay.clone()]))
            .await;
        let respond = async {
            if supported {
                reply(&server, "Bob", &[]).await;
            } else {
                let (mut socket, req) = server.request().await;
                assert_eq!(req[2]["search"], "Bob");
                socket
                    .send(Message::text(
                        json!(["NOTICE", "Search not supported"]).to_string(),
                    ))
                    .await
                    .unwrap();
            }
        };
        timeout(LIMIT, async { tokio::join!(app.collect(), respond) })
            .await
            .unwrap();
        match app.result() {
            Update::Finished(_, text, _) if supported => {
                assert!(text.contains("No matching public names"))
            }
            Update::Failed(_, text, lines) if !supported => {
                assert!(text.contains("No confirmed matches"));
                assert!(
                    lines
                        .iter()
                        .any(|line| line.contains("name search unsupported"))
                );
            }
            _ => panic!("unexpected index result"),
        }
        assert!(!app.session.friend.busy());
        assert_eq!(app.session.repository.current().unwrap(), &before);
    }
    let id = FriendId(3);
    app.friend(input(id, &key.npub())).await;
    assert!(
        matches!(app.result(), Update::Destinations(_, view) if view.configured == [relay] && view.hints.is_empty())
    );
    assert!(
        timeout(Duration::from_millis(40), server.listener.accept())
            .await
            .is_err()
    );
    app.friend(Intent::Search(id, vec![])).await;
    timeout(LIMIT, async {
        tokio::join!(app.collect(), server.friend(None, None))
    })
    .await
    .unwrap();
    assert!(matches!(app.result(), Update::DeviceListUnavailable(..)));
    assert!(app.session.contacts.views().is_empty());
    app.close().await;
}

#[tokio::test]
async fn browsing_two_namesakes_requires_fresh_lookup_and_matching_independent_confirmation() {
    let home = tempfile::tempdir().unwrap();
    let bob = Keys::generate();
    let other = Keys::generate();
    let other_key = AccountId::from_public_key(other.public_key()).unwrap();
    let roster =
        VerifiedInvitation::issue(&bob, &iroh::SecretKey::generate(), Timestamp::now()).unwrap();
    let key = roster.account();
    let (book, server, relay) = setup(&home, key).await;
    let mut app = Fixture::start(book).await;
    let event = |keys: &Keys, at, fields: serde_json::Value| {
        EventBuilder::new(Kind::Metadata, fields.to_string())
            .custom_created_at(Timestamp::from_secs(at))
            .finalize(keys)
            .unwrap()
    };
    let first = event(&bob, 100, json!({"name":"Bob"}));
    let second = event(&other, 100, json!({"display_name":"Bob"}));
    let renamed = event(&bob, 101, json!({"display_name":"Robert","name":"Bob"}));
    let biography = event(&Keys::generate(), 100, json!({"name":"Tom", "about":"Bob"}));
    let unsafe_body = event(
        &Keys::generate(),
        100,
        json!({"name":"Bob", "display_name":"\u{001b}"}),
    );
    for (number, confirmation) in [
        (1, None),
        (2, None),
        (3, Some(KeyConfirmation::Pinned)),
        (4, Some(KeyConfirmation::Compared(other_key))),
        (5, Some(KeyConfirmation::Compared(key))),
    ] {
        let id = FriendId(number);
        let original = app.session.repository.current().unwrap().clone();
        app.friend(input(id, "bOB")).await;
        let Update::Indexes(_, query, choices) = app.result() else {
            panic!("no preview")
        };
        assert_eq!(query, NameQuery::parse("bOB").unwrap());
        assert!(choices.contains(&relay));
        app.friend(Intent::SearchNames(id, vec![relay.clone()]))
            .await;
        let hit = if number <= 3 { &first } else { &renamed };
        let hits = [hit, &second, &biography, &unsafe_body];
        timeout(LIMIT, async {
            tokio::join!(app.collect(), reply(&server, "bOB", &hits))
        })
        .await
        .unwrap();
        let Update::Candidates(_, rows, sources) = app.result() else {
            panic!("missing results")
        };
        assert_eq!(rows.len(), 2);
        assert!(sources.iter().any(|line| line.contains("Excluded 1")));
        assert!(rows.iter().any(|candidate| candidate.account == key));
        assert!(rows.iter().any(|candidate| candidate.account == other_key));
        assert_eq!(&original, app.session.repository.current().unwrap());
        if number == 1 {
            app.friend(Intent::Cancel(id)).await;
            app.friend(Intent::SelectCandidate(id, key)).await;
            assert!(matches!(app.result(), Update::Failed(..)));
            continue;
        }
        app.friend(Intent::SelectCandidate(id, key)).await;
        assert!(
            matches!(app.result(), Update::Destinations(_, d) if d.mode==LookupMode::Candidate && d.account==Some(key) && d.name.is_none() && d.hints.is_empty())
        );
        app.friend(Intent::Search(id, vec![])).await;
        let devices = (number > 2).then_some(roster.event());
        let current = if number == 2 { &first } else { &renamed };
        timeout(LIMIT, async {
            tokio::join!(app.collect(), server.friend(devices, Some(current)))
        })
        .await
        .unwrap();
        let Some(confirmation) = confirmation else {
            assert!(
                matches!(app.result(),Update::DeviceListUnavailable(_, reason, _) if reason.contains("device record"))
            );
            continue;
        };
        let Update::Review(_, preview, lines) = app.result() else {
            panic!("missing review")
        };
        assert_eq!(preview.public_name.unwrap().as_str(), "Robert");
        assert_eq!(
            lines.iter().any(|line| line.contains("Profile changed")),
            number == 3
        );
        app.friend(Intent::Confirm(id, ApprovalAction::Add, confirmation))
            .await;
        assert_eq!(matches!(app.result(), Update::Finished(..)), number == 5);
        assert_eq!(app.session.contacts.len(), usize::from(number == 5));
    }
    app.close().await;
    let book = open(&home);
    assert!(book.owner(roster.primary()).unwrap().is_some());
    assert!(book.current().unwrap().profiles.cached(other_key).is_none());
    assert_eq!(
        book.current()
            .unwrap()
            .profiles
            .cached(key)
            .unwrap()
            .metadata()
            .id(),
        renamed.id
    );
}

#[tokio::test]
async fn self_lookup_refreshes_profile_after_withdrawal_even_when_the_lookup_fails() {
    use crate::storage::sqlite::profiles::metadata::Metadata;

    for (content, unsafe_body) in [
        (r#"{"display_name":"New"}"#, false),
        (r#"{"extra":"nsec1blocked"}"#, true),
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let (identity, _) = account::bootstrap(PROFILE, &book.lock).unwrap();
        let key = identity.account_id;
        let (server, relay) = LocalRelay::start(key).await;
        let row = NostrRow::new(relay.as_str(), RelaySource::User, true, true).unwrap();
        book.save_nostr_policy(NostrPolicy::new(1, vec![row]).unwrap())
            .unwrap();
        let signed = |body, seconds| {
            EventBuilder::new(Kind::Metadata, body)
                .custom_created_at(Timestamp::from_secs(seconds))
                .finalize(identity.authority.signer().unwrap())
                .unwrap()
        };
        let prior = signed(r#"{"display_name":"Old"}"#, 100);
        let prior = Metadata::parse(key, &serde_json::to_string(&prior).unwrap()).unwrap();
        let targets = PublicationTargets {
            relays: vec![relay],
            retry: Retry::RetryTransient,
        };
        book.offline(|db, snapshot| {
            db.approve_review(snapshot, None, Some((&prior, &targets)), Timestamp::now())
        })
        .unwrap();
        let newer = signed(content, 101);
        let mut app = Fixture::start(book).await;
        assert!(app.view().metadata.is_some() && app.session.profile.wake.is_some());
        app.start_search(input(FriendId(1), &key.npub())).await;
        timeout(LIMIT, async {
            tokio::join!(app.collect(), server.friend(None, Some(&newer)))
        })
        .await
        .unwrap();
        assert!(app.view().metadata.is_none());
        let snapshot = app
            .commands
            .try_iter()
            .find_map(|command| match command {
                UiCommand::Profile(Snapshot(view)) => Some(view),
                _ => None,
            })
            .expect("withdrawal must reach the TUI before the lookup result");
        assert_eq!(snapshot, app.view());
        assert!(app.session.profile.wake.is_none());
        match app.result() {
            Update::Failed(_, message, _) if unsafe_body => assert!(!message.contains("blocked")),
            Update::DeviceListUnavailable(..) if !unsafe_body => {}
            _ => panic!("unexpected self lookup result"),
        }
        app.close().await;
    }
}
