use super::*;
use crate::{
    application::discovery::{Mapping, tests::LocalRelay},
    domain::account_profile::{PublicationTargets, Retry},
    network::nip05::Identifier,
    storage::{ProfileLock, StorageProfile, account, sqlite::Repository},
};
use futures_util::SinkExt;
use nostr::event::{Event, Tag};
use serde_json::json;
use tokio_tungstenite::tungstenite::Message;

struct Owner {
    identity: Identity,
    repository: Repository,
    lock: ProfileLock,
    _home: tempfile::TempDir,
}

impl Owner {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let lock = ProfileLock::acquire(home.path()).unwrap();
        let (identity, repository) = account::bootstrap(StorageProfile::DevFile, &lock).unwrap();
        Self {
            identity,
            repository,
            lock,
            _home: home,
        }
    }

    fn signed(&self, content: &str, at: Timestamp) -> Event {
        EventBuilder::new(Kind::Metadata, content)
            .custom_created_at(at)
            .tag(Tag::identifier("one"))
            .tag(Tag::identifier("two"))
            .tag(Tag::identifier("one"))
            .finalize(self.identity.authority.signer().unwrap())
            .unwrap()
    }

    async fn review(&mut self, sources: &[Relay]) -> Preparation {
        let snapshot = self.repository.load().unwrap();
        let name = public_name("Боб".to_owned()).unwrap();
        let Preflight::Checked(preparation) = prepare(&snapshot, sources, &name).await.unwrap()
        else {
            panic!("unexpected approval withdrawal");
        };
        preparation
    }

    fn approve(&mut self, prepared: Prepared, relay: &Relay) {
        let snapshot = self.repository.load().unwrap();
        let targets = PublicationTargets {
            relays: vec![relay.clone()],
            retry: Retry::Once,
        };
        self.repository
            .approve_review(
                &snapshot,
                None,
                Some((&prepared.metadata, &targets)),
                Timestamp::now(),
            )
            .unwrap();
        self.repository = account::reopen(&self.lock).unwrap();
    }

    async fn named_cli(
        &mut self,
        server: &LocalRelay,
        relay: &Relay,
        profile: Option<&Event>,
    ) -> Result<Option<Evidence>> {
        let mapping = Mapping {
            account: self.identity.account_id,
            name: Identifier::parse("amy@example.test").unwrap(),
        };
        let (result, ()) = tokio::join!(
            cli(&mut self.repository, &self.identity, relay, mapping),
            server.read(Kind::Metadata, profile),
        );
        result
    }
}

#[tokio::test]
async fn creation_requires_every_source_and_two_distinct_empty_subscriptions() {
    let mut owner = Owner::new();
    let (a, first) = LocalRelay::start(owner.identity.account_id).await;
    let (b, second) = LocalRelay::start(owner.identity.account_id).await;
    let (single, ()) = tokio::join!(
        owner.review(std::slice::from_ref(&first)),
        a.read(Kind::Metadata, None),
    );
    assert!(single.result.is_err());
    let sources = [first, second];
    let (both, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, None),
        b.read(Kind::Metadata, None),
    );
    let approved = both.result.unwrap().sign(&owner.identity).unwrap();
    assert_eq!(approved.metadata.name(), Some("Боб"));
    assert_eq!(approved.metadata.display_name(), Some("Боб"));
    assert!(approved.preview.previous_display_name.is_none());
    drop(b);
    let (partial, ()) = tokio::join!(owner.review(&sources), a.read(Kind::Metadata, None));
    assert!(partial.result.is_err());
}

#[tokio::test]
async fn same_second_edit_keeps_handle_raw_values_and_ordered_tags_with_partial_coverage() {
    let mut owner = Owner::new();
    let (server, first) = LocalRelay::start(owner.identity.account_id).await;
    let (unavailable, second) = LocalRelay::start(owner.identity.account_id).await;
    drop(unavailable);
    let input = r#"{"name":"old","display_name":"Old Bob","nip05":"amy@example.test","about":"bio","picture":"https://example.test","x\u001b":{"n":[184467440737095516161,0.123456789012345678901,-0,1.300e-09]}}"#;
    let prior = owner.signed(input, Timestamp::now());
    let sources = [first, second.clone()];
    let (result, ()) = tokio::join!(
        owner.review(&sources),
        server.read(Kind::Metadata, Some(&prior)),
    );
    let prepared = result.result.unwrap().sign(&owner.identity).unwrap();
    assert_eq!(prepared.preview.incomplete, [second]);
    assert_eq!(
        prepared.preview.previous_display_name.as_deref(),
        Some("Old Bob")
    );
    assert!(!prepared.preview.preserved.contains('\x1b'));
    let event: Event = serde_json::from_str(prepared.metadata.json()).unwrap();
    event.verify().unwrap();
    assert!(event.created_at > prior.created_at);
    assert_eq!(event.tags, prior.tags);
    let mut expected: BTreeMap<String, &RawValue> = serde_json::from_str(input).unwrap();
    let draft = to_raw_value("Боб").unwrap();
    expected.insert("display_name".into(), &draft);
    assert_eq!(event.content, serde_json::to_string(&expected).unwrap());
}

#[tokio::test]
async fn stale_complete_profile_cannot_hide_a_newer_interrupted_or_conflicting_result() {
    let mut owner = Owner::new();
    let (a, first) = LocalRelay::start(owner.identity.account_id).await;
    let (b, second) = LocalRelay::start(owner.identity.account_id).await;
    let sources = [first.clone(), second];
    let old = owner.signed("{}", Timestamp::from_secs(10));
    let new = owner.signed("{}", Timestamp::from_secs(11));
    let conflict = owner.signed(r#"{"name":"Other"}"#, new.created_at);
    let (interrupted, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, Some(&old)),
        async {
            let (mut socket, request) = b.request().await;
            socket
                .send(Message::text(json!(["EVENT", request[1], new]).to_string()))
                .await
                .unwrap();
        }
    );
    assert!(interrupted.result.is_err());
    let snapshot = owner.repository.load().unwrap();
    owner
        .repository
        .remember(&snapshot, owner.identity.account_id, &interrupted.evidence)
        .unwrap();
    let (stale, ()) = tokio::join!(
        owner.review(std::slice::from_ref(&first)),
        a.read(Kind::Metadata, Some(&old))
    );
    assert!(stale.result.is_err());
    let (competing, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, Some(&new)),
        b.read(Kind::Metadata, Some(&conflict))
    );
    assert!(competing.result.is_err());
    assert_eq!(competing.evidence.len(), 2);
}

#[tokio::test]
async fn rejects_ambiguous_malformed_future_unsafe_and_forged_profiles() {
    let mut owner = Owner::new();
    let (server, relay) = LocalRelay::start(owner.identity.account_id).await;
    let at = Timestamp::from_secs(10);
    let mut forged = owner.signed("{}", at);
    forged.content.push(' ');
    for event in [
        owner.signed("[]", at),
        owner.signed(r#"{"x":0,"\u0078":1}"#, at),
        owner.signed(r#"{"display_name":"\u202ehidden"}"#, at),
        owner.signed(&json!({"name":"fe".repeat(32)}).to_string(), at),
        owner.signed("{}", Timestamp::max()),
        forged,
    ] {
        let (failed, ()) = tokio::join!(
            owner.review(std::slice::from_ref(&relay)),
            server.read(Kind::Metadata, Some(&event)),
        );
        assert!(failed.result.is_err());
    }
}

#[tokio::test]
async fn cli_then_interactive_edit_keeps_nip05_and_never_relays_extra_fields_without_review() {
    let mut owner = Owner::new();
    let (server, relay) = LocalRelay::start(owner.identity.account_id).await;
    let initial = owner
        .named_cli(&server, &relay, None)
        .await
        .unwrap()
        .unwrap();
    let repeated = owner
        .named_cli(&server, &relay, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial.json(), repeated.json());
    let (edited, ()) = tokio::join!(
        owner.review(std::slice::from_ref(&relay)),
        server.read(Kind::Metadata, Some(initial.event())),
    );
    let prepared = edited.result.unwrap().sign(&owner.identity).unwrap();
    let event: Event = serde_json::from_str(prepared.metadata.json()).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&event.content).unwrap(),
        json!({"nip05":"amy@example.test","name":"Боб","display_name":"Боб"})
    );
    owner.approve(prepared, &relay);
    let error = owner.named_cli(&server, &relay, None).await.unwrap_err();
    assert!(error.to_string().contains("use Profile"));
    assert!(
        owner
            .named_cli(&server, &relay, Some(initial.event()))
            .await
            .is_err()
    );
    assert!(
        owner
            .named_cli(&server, &relay, Some(&event))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn interactive_first_blocks_minimal_cli_publication_after_stop_and_restart() {
    let mut owner = Owner::new();
    let (a, first) = LocalRelay::start(owner.identity.account_id).await;
    let (b, second) = LocalRelay::start(owner.identity.account_id).await;
    let sources = [first, second];
    let (prepared, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, None),
        b.read(Kind::Metadata, None),
    );
    let prepared = prepared.result.unwrap().sign(&owner.identity).unwrap();
    let event: Event = serde_json::from_str(prepared.metadata.json()).unwrap();
    owner.approve(prepared, &sources[0]);
    let (retry, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, None),
        b.read(Kind::Metadata, None),
    );
    let repeated = retry.result.unwrap().sign(&owner.identity).unwrap();
    assert_eq!(
        repeated.metadata.json(),
        serde_json::to_string(&event).unwrap()
    );
    let snapshot = owner.repository.load().unwrap();
    let changed = public_name("New name".to_owned()).unwrap();
    let (replacement, (), ()) = tokio::join!(
        prepare(&snapshot, &sources, &changed),
        a.read(Kind::Metadata, None),
        b.read(Kind::Metadata, None),
    );
    assert!(
        matches!(replacement.unwrap(), Preflight::Checked(Preparation { result: Err(error), .. }) if error.to_string().contains("Reapprove"))
    );
    owner
        .repository
        .revoke_publication(&snapshot, PublicationKind::Metadata)
        .unwrap();
    owner.repository = account::reopen(&owner.lock).unwrap();
    let (stopped, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, None),
        b.read(Kind::Metadata, None),
    );
    assert!(stopped.result.is_err());
    assert!(owner.named_cli(&a, &sources[0], None).await.is_err());
    let error = owner
        .named_cli(&b, &sources[1], Some(&event))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("missing nip05"));
}

#[tokio::test]
async fn withdrawn_destinations_cannot_authorise_replay_after_reopening() {
    use crate::domain::{
        nostr::{NostrPolicy, NostrRow},
        relay::RelaySource,
    };

    let mut owner = Owner::new();
    let account = owner.identity.account_id;
    let (a, first) = LocalRelay::start(account).await;
    let (b, second) = LocalRelay::start(account).await;
    let at = Timestamp::from_secs(100);
    let approved = owner.signed(r#"{"name":"old","display_name":"Боб"}"#, at);
    let profile = Metadata::parse(account, &serde_json::to_string(&approved).unwrap()).unwrap();
    let targets = PublicationTargets {
        relays: vec![first.clone()],
        retry: Retry::Once,
    };
    let initial = owner.repository.load().unwrap();
    let approved_state = owner
        .repository
        .approve_review(&initial, None, Some((&profile, &targets)), at)
        .unwrap();
    let attempted = owner
        .repository
        .reserve_round(
            &approved_state,
            &[(PublicationKind::Metadata, first.clone())],
            at,
        )
        .unwrap();
    let policy = |publish_first| {
        NostrPolicy::new(
            1,
            vec![
                NostrRow::new(first.as_str(), RelaySource::User, true, publish_first).unwrap(),
                NostrRow::new(second.as_str(), RelaySource::User, true, true).unwrap(),
            ],
        )
        .unwrap()
    };
    let disabled = owner
        .repository
        .restrict_discovery(&attempted, &policy(true), &policy(false))
        .unwrap();
    owner
        .repository
        .restrict_discovery(&disabled, &policy(false), &policy(true))
        .unwrap();
    owner.repository = account::reopen(&owner.lock).unwrap();
    let sources = [first, second];
    let (empty, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, None),
        b.read(Kind::Metadata, None),
    );
    assert!(
        matches!(empty.result, Err(error) if error.to_string().contains("No complete response"))
    );
    let (confirmed, (), ()) = tokio::join!(
        owner.review(&sources),
        a.read(Kind::Metadata, None),
        b.read(Kind::Metadata, Some(&approved)),
    );
    assert!(matches!(confirmed.result, Ok(Candidate::Replace { .. })));
}

#[tokio::test]
async fn failed_cli_binding_still_prevents_overwrite_on_an_empty_relay() {
    let mut owner = Owner::new();
    let (server, relay) = LocalRelay::start(owner.identity.account_id).await;
    let other = owner.signed(
        r#"{"nip05":"other@example.test"}"#,
        Timestamp::from_secs(10),
    );
    let error = owner
        .named_cli(&server, &relay, Some(&other))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("different nip05"));
    assert!(owner.named_cli(&server, &relay, None).await.is_err());
}

#[tokio::test]
async fn cli_checks_nip05_independently_of_display_cache_eligibility() {
    let mut owner = Owner::new();
    let (server, relay) = LocalRelay::start(owner.identity.account_id).await;
    let matching = owner.signed(
        r#"{"nip05":"amy@example.test","display_name":""}"#,
        Timestamp::from_secs(10),
    );
    assert!(
        owner
            .named_cli(&server, &relay, Some(&matching))
            .await
            .unwrap()
            .is_none()
    );
    assert!(owner.named_cli(&server, &relay, None).await.is_err());
}

#[tokio::test]
async fn escaped_key_markers_never_enter_owner_evidence_or_error_output() {
    let mut owner = Owner::new();
    let (server, relay) = LocalRelay::start(owner.identity.account_id).await;
    let unsafe_profile = owner.signed(
        r#"{"nip05":"amy@example.test","extra":["nse\u00631blocked"]}"#,
        Timestamp::from_secs(10),
    );
    let before = owner.repository.load().unwrap();
    let draft = public_name("Bob".to_owned()).unwrap();
    let (review, ()) = tokio::join!(
        prepare(&before, std::slice::from_ref(&relay), &draft),
        server.read(Kind::Metadata, Some(&unsafe_profile)),
    );
    assert!(matches!(review, Err(error) if error.to_string() == "Unsafe signed profile content."));
    let error = owner
        .named_cli(&server, &relay, Some(&unsafe_profile))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Unsafe signed profile content.");
    assert!(!format!("{error:#}").contains("blocked"));
    assert_eq!(owner.repository.load().unwrap(), before);
}

#[tokio::test]
async fn cli_short_public_prefix_survives_extra_fields_and_interactive_rename() {
    let mut owner = Owner::new();
    let account = owner.identity.account_id;
    let (server, relay) = LocalRelay::start(account).await;
    let mapping = || Mapping {
        account,
        name: Identifier::parse("nsec1short@example.test").unwrap(),
    };
    let profile = owner.signed(
        r#"{ "about" : "test", "nip05" : "nsec1short@example.test", "name":"existing" }"#,
        Timestamp::from_secs(99),
    );
    let (existing, ()) = tokio::join!(
        cli(&mut owner.repository, &owner.identity, &relay, mapping()),
        server.read(Kind::Metadata, Some(&profile)),
    );
    assert!(existing.unwrap().is_none());
    let (review, ()) = tokio::join!(
        owner.review(std::slice::from_ref(&relay)),
        server.read(Kind::Metadata, Some(&profile)),
    );
    let prepared = review.result.unwrap().sign(&owner.identity).unwrap();
    let event: Event = serde_json::from_str(prepared.metadata.json()).unwrap();
    assert_eq!(profile.tags, event.tags);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&event.content).unwrap(),
        json!({"about":"test","name":"existing","display_name":"Боб","nip05":mapping().name.as_str()})
    );
    owner.approve(prepared, &relay);
    let stored = owner.repository.load().unwrap();
    assert_eq!(
        stored.profiles.cached(account).unwrap().metadata().id(),
        event.id
    );
}

#[test]
fn address_exception_excludes_other_fields_domains_nested_values_and_full_keys() {
    let owner = Owner::new();
    let account = owner.identity.account_id;
    for fields in [
        json!({"nip05":format!("nsec1{}@example.test", "z".repeat(AccountId::NPUB_LEN-5))}),
        json!({"nip05":"nsec1short@nsec1hidden.example.test"}),
        json!({"nested":{"nip05":"nsec1short@example.test"}}),
        json!({"nip05":"nsec1short@example.test", "other":"nsec1hidden"}),
    ] {
        let event = owner.signed(&fields.to_string(), Timestamp::from_secs(100));
        let json = serde_json::to_string(&event).unwrap();
        let proof = Evidence::parse(account, &json).unwrap();
        assert!(Metadata::check_evidence(&proof).is_err());
        assert!(Metadata::parse(account, &json).is_err());
    }
}

#[tokio::test]
async fn cli_conflicting_unsafe_profile_revokes_approval_without_persisting_the_body() {
    let mut owner = Owner::new();
    let account = owner.identity.account_id;
    let (server, relay) = LocalRelay::start(account).await;
    let at = Timestamp::from_secs(101);
    let approved = owner.signed(r#"{"name":"old","display_name":"Боб"}"#, at);
    let profile = Metadata::parse(account, &serde_json::to_string(&approved).unwrap()).unwrap();
    let target = PublicationTargets {
        relays: vec![relay.clone()],
        retry: Retry::RetryTransient,
    };
    let initial = owner.repository.load().unwrap();
    owner
        .repository
        .approve_review(&initial, None, Some((&profile, &target)), at)
        .unwrap();
    let conflict = owner.signed(r#"{"extra":"nsec1blocked"}"#, at);
    let error = owner
        .named_cli(&server, &relay, Some(&conflict))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), UNSAFE.0);
    let after = account::reopen(&owner.lock).unwrap().load().unwrap();
    assert!(
        after
            .discovery
            .publication(PublicationKind::Metadata)
            .is_none()
    );
    assert_eq!(after.discovery.evidence, initial.discovery.evidence);
    assert_eq!(after.profiles.cached(account).unwrap().metadata(), &profile);
}
