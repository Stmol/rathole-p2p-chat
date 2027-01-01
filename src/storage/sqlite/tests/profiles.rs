use super::*;
use crate::{
    domain::{
        account_profile::Kind,
        contact::{Alias, ApprovalAction},
        friend::RefreshResult,
        nostr::{MAX_RELAYS, NostrPolicy, Relay, RelayHint},
    },
    network::{discovery::evidence::Evidence, nip05::Identifier},
    storage::sqlite::profiles::{CachedProfile, State, metadata::Metadata, refresh::RefreshCheck},
};

const NOW: Timestamp = Timestamp::from_secs(100);
const LABELS: &str =
    r#"{"name":"bob","display_name":"Боб","extra":{"name":"\u0061","data":[1,-2,3.5,true,null]}}"#;

fn signed(keys: &Keys, content: &str, time: Timestamp) -> String {
    let event = EventBuilder::new(nostr::event::Kind::Metadata, content)
        .tag(Tag::identifier("extension"))
        .custom_created_at(time)
        .finalize(keys)
        .unwrap();
    serde_json::to_string(&event).unwrap()
}

fn cached(keys: &Keys, content: &str) -> CachedProfile {
    let author = AccountId::from_public_key(keys.public_key()).unwrap();
    let json = signed(keys, content, Timestamp::from_secs(90));
    CachedProfile::new(Metadata::parse(author, &json).unwrap(), NOW).unwrap()
}

fn relay() -> Relay {
    Relay::saved("wss://approved.example").unwrap()
}

#[test]
fn metadata_requires_a_signed_bounded_object_with_unambiguous_safe_labels() {
    let keys = Keys::generate();
    let author = AccountId::from_public_key(keys.public_key()).unwrap();
    let json = signed(&keys, LABELS, NOW);
    let parsed = Metadata::parse(author, &json).unwrap();
    assert_eq!(parsed.name(), Some("bob"));
    assert_eq!(parsed.display_name(), Some("Боб"));
    assert_eq!(parsed.json(), json);
    assert!(!format!("{parsed:?}").contains("bob"));
    assert!(
        Evidence::parse(author, &json)
            .unwrap()
            .check_binding(&Identifier::parse("bob@example.test").unwrap())
            .is_err()
    );
    assert!(Metadata::parse(account(), &json).is_err());
    assert!(
        Metadata::parse(
            author,
            &roster(&keys, &[&SecretKey::generate()], &[], 100).json()
        )
        .is_err()
    );
    let other = signed(&keys, "{}", NOW);
    let other: serde_json::Value = serde_json::from_str(&other).unwrap();
    let original: serde_json::Value = serde_json::from_str(&json).unwrap();
    for field in ["id", "sig"] {
        let wrong = json.replace(
            original[field].as_str().unwrap(),
            other[field].as_str().unwrap(),
        );
        assert!(Metadata::parse(author, &wrong).is_err());
    }
    assert!(Metadata::parse(author, &signed(&keys, "{}", Timestamp::max())).is_err());
    assert!(CachedProfile::new(parsed, Timestamp::from_secs(99)).is_err());
    for invalid in [
        "[]",
        "false",
        r#"{"name":null}"#,
        r#"{"display_name":5}"#,
        r#"{"name":"a","na\u006de":"b"}"#,
        r#"{"display_name":"x","display_name":"y"}"#,
        r#"{"name":"line\nfeed"}"#,
        r#"{"display_name":"\u202eunsafe"}"#,
        r#"{"name":"text-nSeC1blocked"}"#,
        r#"{"unknown":"ncryptsec1blocked"}"#,
        r#"{"about":{"nested":["nse\u00631blocked"]}}"#,
        r#"{"extra":[{"\u006eCryptSec1blocked":true}]}"#,
        r#"{"nsec\u0031blocked":null}"#,
        r#"{"extra":"nsec\u0031blocked","extra":"safe"}"#,
        r#"{"extra":{"duplicate":"nsec\u0031blocked","duplicate":"safe"}}"#,
        &format!(r#"{{"name":"{}"}}"#, "é".repeat(65)),
        &format!(r#"{{"about":"{}"}}"#, "a".repeat(65536)),
    ] {
        let error = Metadata::parse(author, &signed(&keys, invalid, NOW)).unwrap_err();
        assert!(!format!("{error:#}").contains(invalid));
        assert!(!format!("{error:#}").contains("blocked"));
    }
}

#[test]
fn own_cache_is_independent_of_approval_and_is_cleared_on_identity_change() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let keys = Keys::generate();
    let device = SecretKey::generate();
    let profile = cached(&keys, LABELS);
    let author = profile.metadata().account();
    let local =
        LocalIdentity::new(author, peer_id_from_secret(&device), Role::Owner(None)).unwrap();
    let mut repo = Repository::create(&path, &local).unwrap();
    let initial = repo.load().unwrap();
    let named = repo
        .set_display_name(&initial, Alias::new("Private".into()).unwrap())
        .unwrap();
    let approved = repo
        .approve_publication(
            &named,
            Kind::Metadata,
            &signed(&keys, "{}", NOW),
            &[relay()],
            true,
            NOW,
        )
        .unwrap();
    let stored = repo.cache_profile(&approved, &profile).unwrap();
    assert_eq!(stored.discovery, approved.discovery);
    assert_eq!(stored.display_name, named.display_name);
    let state = repo.set_refresh_relays(&stored, &[relay()]).unwrap();
    drop(repo);

    let mut repo = Repository::open(&path).unwrap();
    assert_eq!(repo.load().unwrap(), state);
    let owner = Keys::generate();
    let next = AccountId::from_public_key(owner.public_key()).unwrap();
    repo.request(&local, next, &Request::create(next, &device).unwrap())
        .unwrap();
    let pending = repo.load().unwrap();
    assert!(pending.discovery.publication(Kind::Metadata).is_none());
    assert_eq!(pending.profiles, State::default());
    let profile = cached(&owner, "{}");
    assert!(repo.cache_profile(&pending, &profile).is_err());
    assert!(repo.set_refresh_relays(&pending, &[relay()]).is_err());
    repo.link(
        &pending.local,
        test_roster(
            &owner,
            &[&SecretKey::generate(), &device],
            &[],
            Timestamp::now().as_secs(),
        ),
    )
    .unwrap();
    let linked = repo.load().unwrap();
    assert_eq!(
        repo.cache_profile(&linked, &profile)
            .unwrap()
            .profiles
            .cached(next),
        Some(&profile)
    );
}

#[test]
fn only_approved_friends_are_cached_and_final_removal_preserves_history() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let initial = repo.load().unwrap();
    let keys = Keys::generate();
    let profile = cached(&keys, LABELS);
    let author = profile.metadata().account();
    let event = Evidence::parse(author, profile.metadata().json()).unwrap();
    let prior = repo.remember(&initial, author, &[event]).unwrap();
    assert!(repo.cache_profile(&prior, &profile).is_err());
    assert_eq!(repo.load().unwrap(), prior);
    let primary = SecretKey::generate();
    let secondary = SecretKey::generate();
    let invitation = || test_roster(&keys, &[&primary, &secondary], &[], 100);
    let wrong = cached(&Keys::generate(), "{}");
    assert!(
        repo.accept_reviewed(
            &prior,
            invitation(),
            ApprovalAction::Add,
            None,
            Some(&wrong),
            || NOW
        )
        .is_err()
    );
    assert_eq!(repo.load().unwrap(), prior);
    let approved = repo
        .accept_reviewed(
            &prior,
            invitation(),
            ApprovalAction::Add,
            None,
            Some(&profile),
            || NOW,
        )
        .unwrap();
    let first = approved.owner(&peer_id_from_secret(&primary)).unwrap();
    let alias = Alias::new("Local".into()).unwrap();
    let named = repo
        .apply(&approved, Edit::Rename(first.contact, alias.clone()))
        .unwrap();
    assert!(repo.cache_profile(&approved, &profile).is_err());
    let partial = repo.apply(&named, Edit::Remove(first.id)).unwrap();
    drop(repo);

    let mut repo = Repository::open(&path).unwrap();
    let current = repo.load().unwrap();
    assert_eq!(current, partial);
    assert_eq!(current.profiles.cached(author), Some(&profile));
    let updated = CachedProfile::new(
        Metadata::parse(author, &signed(&keys, "{}", NOW)).unwrap(),
        NOW,
    )
    .unwrap();
    let renamed = repo.cache_profile(&current, &updated).unwrap();
    assert_eq!(renamed.profiles.cached(author), Some(&updated));
    assert!(repo.cache_profile(&renamed, &profile).is_err());
    let removed = repo
        .apply(&renamed, Edit::RemoveContact(first.contact))
        .unwrap();
    assert_eq!(removed.profiles.cached(author), None);
    assert_eq!(removed.contact(first.contact).unwrap().alias, Some(alias));
    assert_eq!(removed.discovery, prior.discovery);
    assert!(repo.cache_profile(&removed, &profile).is_err());
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), removed);
}

#[test]
fn refresh_is_opt_in_stale_safe_and_survives_restart_until_withdrawn_or_removed() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let device = peer();
    repo.add_device(&device).unwrap();
    let friend = roster(&Keys::generate(), &[&SecretKey::generate()], &[], 100);
    approve(&mut repo, &friend).unwrap();
    let original = repo.load().unwrap();
    let grant = original.owner(friend.primary()).unwrap();
    let contact = grant.contact;
    let check = RefreshCheck::new(RefreshResult::Success, NOW).unwrap();
    assert!(repo.record_refresh(&original, contact, check).is_err());
    let hint = RelayHint::parse("wss://hint.example").unwrap();
    for invalid in [
        vec![relay(), relay()],
        vec![hint.relay().clone()],
        vec![Relay::parse("wss://one-shot.example/path?secret").unwrap()],
        (0..=MAX_RELAYS)
            .map(|id| Relay::saved(&format!("wss://r{id}.example")).unwrap())
            .collect(),
    ] {
        assert!(repo.set_refresh_relays(&original, &invalid).is_err());
        assert_eq!(repo.load().unwrap(), original);
    }
    let approved = repo.set_refresh_relays(&original, &[relay()]).unwrap();
    assert!(
        repo.record_refresh(&approved, original.owner(&device).unwrap().contact, check)
            .is_err()
    );
    for next_eligible in [Timestamp::zero(), Timestamp::max()] {
        assert!(RefreshCheck::new(check.result, next_eligible).is_err());
    }
    let active = crate::domain::nostr::NostrRow::new(
        relay().as_str(),
        crate::domain::relay::RelaySource::User,
        true,
        false,
    )
    .unwrap();
    let mut current = repo
        .restrict_discovery(
            &approved,
            &NostrPolicy::new(1, vec![active.clone()]).unwrap(),
            &NostrPolicy::new(
                1,
                vec![
                    active,
                    crate::domain::nostr::NostrRow::new(
                        "wss://another.example",
                        crate::domain::relay::RelaySource::User,
                        true,
                        false,
                    )
                    .unwrap(),
                ],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(current.profiles.refresh_relays(), &[relay()].into());
    for (time, result) in [
        (101, RefreshResult::Success),
        (102, RefreshResult::Empty),
        (103, RefreshResult::Failure),
    ] {
        let check = RefreshCheck::new(result, Timestamp::from_secs(time)).unwrap();
        let saved = repo.record_refresh(&current, contact, check).unwrap();
        assert!(repo.set_refresh_relays(&current, &[]).is_err());
        drop(repo);
        repo = Repository::open(&path).unwrap();
        current = repo.load().unwrap();
        assert_eq!(current, saved);
        assert_eq!(current.profiles.check(contact), Some(&check));
    }
    let disabled = repo.set_refresh_relays(&current, &[]).unwrap();
    let empty = NostrPolicy::new(1, vec![]).unwrap();
    assert_eq!(disabled.profiles, State::default());
    assert!(repo.record_refresh(&current, contact, check).is_err());
    let enabled = repo.set_refresh_relays(&disabled, &[relay()]).unwrap();
    let scheduled = repo.record_refresh(&enabled, contact, check).unwrap();
    let restricted = repo.restrict_discovery(&scheduled, &empty, &empty).unwrap();
    assert_eq!(restricted, disabled);
    let enabled = repo.set_refresh_relays(&restricted, &[relay()]).unwrap();
    let scheduled = repo.record_refresh(&enabled, contact, check).unwrap();
    let removed = repo.apply(&scheduled, Edit::Remove(grant.id)).unwrap();
    assert_eq!(removed.profiles, enabled.profiles);
    assert!(repo.record_refresh(&removed, contact, check).is_err());
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), removed);
}

#[test]
fn corrupt_derived_fields_and_invalid_schedules_reject_the_complete_snapshot() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let keys = Keys::generate();
    let friend = roster(&keys, &[&SecretKey::generate()], &[], 100);
    approve(&mut repo, &friend).unwrap();
    let initial = repo.load().unwrap();
    let contact = initial.owner(friend.primary()).unwrap().contact;
    let approved = repo.set_refresh_relays(&initial, &[relay()]).unwrap();
    let named = repo
        .cache_profile(&approved, &cached(&keys, LABELS))
        .unwrap();
    let expected = repo
        .record_refresh(
            &named,
            contact,
            RefreshCheck::new(RefreshResult::Empty, NOW).unwrap(),
        )
        .unwrap();
    let db = repo.connection.as_mut().unwrap();
    db.pragma_update(None, "foreign_keys", false).unwrap();
    for sql in [
        "UPDATE profiles SET name=NULL",
        "UPDATE profiles SET display_name='injected'",
        "UPDATE profiles SET event_id='wrong'",
        "UPDATE profiles SET created_at=created_at+1",
        "UPDATE profiles SET fetched_at=created_at-1",
        "UPDATE profiles SET event='malformed'",
        "UPDATE refresh_relays SET relay='wss://noncanonical.example'",
        "UPDATE refresh_checks SET next_eligible=-1",
        "UPDATE refresh_checks SET result='unknown'",
        "DELETE FROM refresh_relays",
        "UPDATE refresh_checks SET contact=contact+1",
        "DELETE FROM grants",
    ] {
        let transaction = db.transaction().unwrap();
        assert_eq!(transaction.execute(sql, []).unwrap(), 1);
        let error = crate::storage::sqlite::snapshot::read(&transaction).unwrap_err();
        assert!(!format!("{error:#}").contains("injected"));
        transaction.rollback().unwrap();
    }
    db.pragma_update(None, "foreign_keys", true).unwrap();
    assert_eq!(repo.load().unwrap(), expected);
}
