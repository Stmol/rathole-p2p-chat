use super::*;
use crate::{
    domain::{
        account_profile::Outcome,
        friend::{FriendId, FriendIntent, FriendUpdate, MaskedInput},
        nostr::NostrEdit,
        relay::{IrohEdit, SettingsRevision},
    },
    network::chat::IrohPathMode,
};

impl Fixture {
    pub(super) async fn nostr(&mut self, edit: NostrEdit) -> Vec<UiCommand> {
        let revision = self.session.settings_revision;
        self.session
            .handle_effect(UiEffect::EditNostr { revision, edit })
            .await
            .unwrap();
        self.commands.try_iter().collect()
    }

    async fn iroh(&mut self, edit: IrohEdit) -> Vec<UiCommand> {
        let revision = self.session.settings_revision;
        self.session
            .handle_effect(UiEffect::EditIroh { revision, edit })
            .await
            .unwrap();
        self.commands.try_iter().collect()
    }
}

#[tokio::test]
async fn mixed_policy_edits_reject_reused_indices_and_rollback_exact_bytes() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    configure(&mut book, &[]);
    let mut app = Fixture::start(book).await;
    let original = app.session.transport.endpoint().clone();
    let relay = "ws://127.0.0.1:7777";
    let add = || NostrEdit::Add(relay.into());
    let saved = app.nostr(add()).await;
    assert!(
        matches!(saved.last(),Some(UiCommand::SettingsApplied{nostr,..}) if nostr.rows().len()==1)
    );
    let obsolete = app.session.settings_revision;
    app.nostr(NostrEdit::Remove { index: 0 }).await;
    app.nostr(add()).await;
    app.session
        .handle_effect(UiEffect::EditNostr {
            revision: obsolete,
            edit: NostrEdit::Publish {
                index: 0,
                enabled: true,
            },
        })
        .await
        .unwrap();
    assert!(
        matches!(app.commands.try_recv(),Ok(UiCommand::SettingsError(message)) if message.contains("changed"))
    );
    app.nostr(NostrEdit::Search {
        index: 0,
        enabled: true,
    })
    .await;
    assert!(app.view().targets.is_empty());
    assert!(!original.is_closed());
    let path = app.session.settings.config_path().to_owned();
    let previous = std::fs::read(&path).unwrap();
    let first = || IrohEdit::Add("https://relay.example.test/route-marker".into());
    app.session.fail_bind = true;
    let failed = app.iroh(first()).await;
    assert!(
        matches!(failed.as_slice(),[UiCommand::SettingsError(message)] if message.contains("restored"))
    );
    assert_eq!(std::fs::read(&path).unwrap(), previous);
    assert!(!original.is_closed());
    app.session.fail_bind = false;
    let applied = app.iroh(first()).await;
    assert!(original.is_closed());
    assert!(!format!("{applied:?}").contains("route-marker"));
    let duplicate = app.iroh(first()).await;
    assert!(
        matches!(duplicate.as_slice(), [UiCommand::SettingsError(message)] if message.contains("Iroh") && message.contains("duplicate") && !message.contains("route-marker"))
    );
    let obsolete = app.session.settings_revision;
    app.iroh(IrohEdit::Remove { index: 0 }).await;
    app.iroh(first()).await;
    app.session
        .handle_effect(UiEffect::EditIroh {
            revision: obsolete,
            edit: IrohEdit::Remove { index: 0 },
        })
        .await
        .unwrap();
    assert!(matches!(
        app.commands.try_recv(),
        Ok(UiCommand::SettingsError(_))
    ));
    app.nostr(NostrEdit::Publish {
        index: 0,
        enabled: true,
    })
    .await;
    assert_eq!(app.view().targets.len(), 1);
    let expected = app.session.settings.settings().clone();
    assert!(expected.relays()[0].url.ends_with("/route-marker"));
    assert!(expected.nostr().rows()[0].search);
    assert_eq!(expected.mode(), IrohPathMode::DirectOnly);
    app.close().await;
    assert_eq!(
        open(&home)
            .lock
            .settings(PROFILE)
            .unwrap()
            .inspect()
            .unwrap()
            .1,
        expected
    );
}

#[tokio::test]
async fn changed_then_restored_policy_cannot_revalidate_pending_work() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (server, relay) = LocalRelay::start(account).await;
    configure(
        &mut book,
        &[
            relay.clone(),
            Relay::saved("wss://hint.example.org").unwrap(),
        ],
    );
    let mut app = Fixture::start(book).await;
    let hints = app.view().hints;
    let id = ShareId(RequestId(1));
    app.action(ReviewShare(id, hints.clone()));
    let late = timeout(LIMIT, app.session.profile.next()).await.unwrap();
    let messages = app.nostr(NostrEdit::Remove { index: 1 }).await;
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, UiCommand::Profile(Failed(..))))
    );
    app.nostr(NostrEdit::Add("wss://hint.example.org".into()))
        .await;
    app.session.handle_profile_event(late).unwrap();
    app.action(ConfirmShare(id, hints));
    assert!(matches!(
        app.updates().as_slice(),
        [Snapshot(_), Failed(..)]
    ));
    assert!(app.session.profile.clipboard.is_empty());
    let id = PublishId(RequestId(2));
    app.action(ReviewPublication(
        id,
        devices(vec![relay.clone()], Retry::Once),
        vec![],
    ));
    app.advance().await;
    assert!(matches!(app.updates().last(), Some(PublicationReady(..))));
    app.nostr(NostrEdit::Publish {
        index: 1,
        enabled: true,
    })
    .await;
    app.nostr(NostrEdit::Publish {
        index: 1,
        enabled: false,
    })
    .await;
    app.action(ConfirmPublication(id, devices(vec![relay], Retry::Once)));
    assert!(matches!(app.updates().last(), Some(Failed(..))));
    assert!(app.view().publication.is_none());
    app.nostr(NostrEdit::Search {
        index: 0,
        enabled: true,
    })
    .await;
    let req = FriendId(1);
    let preview =
        |id| UiEffect::Friend(FriendIntent::Preview(id, MaskedInput::new(account.npub())));
    app.session.handle_effect(preview(req)).await.unwrap();
    assert!(
        matches!(app.commands.try_recv(),Ok(UiCommand::Friend(FriendUpdate::Destinations(_,d))) if d.configured.len()==1)
    );
    app.session
        .handle_effect(UiEffect::Friend(FriendIntent::Search(req, vec![])))
        .await
        .unwrap();
    let (late, ()) = timeout(LIMIT, async {
        tokio::join!(app.session.friend.next(), server.friend(None, None))
    })
    .await
    .unwrap();
    let cancelled = app
        .nostr(NostrEdit::Search {
            index: 0,
            enabled: false,
        })
        .await;
    assert!(
        cancelled
            .iter()
            .any(|m| matches!(m, UiCommand::Friend(FriendUpdate::Failed(id,..)) if *id==req))
    );
    app.session
        .handle_effect(preview(FriendId(2)))
        .await
        .unwrap();
    assert!(
        matches!(app.commands.try_recv(),Ok(UiCommand::Friend(FriendUpdate::Destinations(_,d))) if d.configured.is_empty())
    );
    app.nostr(NostrEdit::Search {
        index: 0,
        enabled: true,
    })
    .await;
    app.session.complete_friend(late).unwrap();
    assert!(app.commands.try_recv().is_err());
    assert!(
        timeout(Duration::from_millis(25), server.listener.accept())
            .await
            .is_err()
    );
    app.close().await;
}

#[tokio::test]
async fn withdrawal_survives_divergence_or_uncertain_sync_after_permission_commit() {
    for divergence in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let mut book = open(&home);
        let owner = book.current().unwrap().local.account();
        let (_relay, target) = LocalRelay::start(owner).await;
        configure(&mut book, std::slice::from_ref(&target));
        book.review_publication(vec![target], Retry::RetryTransient)
            .unwrap()
            .approve(&mut book)
            .unwrap();
        let mut app = Fixture::start(book).await;
        let edit = NostrEdit::Remove { index: 0 };
        let message = if divergence {
            app.session.settings.diverge_before_replace();
            let commands = app.nostr(edit).await;
            let Some(UiCommand::SettingsBlocked(message)) = commands.last() else {
                panic!("divergent file must block edits");
            };
            assert!(message.contains("changed externally"));
            message.clone()
        } else {
            app.session.settings.fail_parent_sync(2);
            let error = app
                .session
                .edit_settings(
                    SettingsRevision::default(),
                    crate::application::chat_session::settings::Edit::Nostr(edit),
                )
                .await
                .unwrap_err();
            let error = crate::application::chat_session::settings::fatal("Update settings", error);
            assert!(error.to_string().contains("uncertain durability"));
            error.to_string()
        };
        assert!(
            message.contains("consent withdrawn")
                && message.contains("LAN")
                && !message.contains("injected"),
            "{message}"
        );
        assert!(!app.view().publication.unwrap().targets[0].enabled);
        app.close().await;
    }
}

#[tokio::test]
async fn withdrawal_survives_write_failure_late_ack_and_readding_the_destination() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let owner = book.current().unwrap().local.account();
    let (first, a) = LocalRelay::start(owner).await;
    let (second, b) = LocalRelay::start(owner).await;
    let targets = vec![a.clone(), b.clone()];
    configure(&mut book, &targets);
    book.review_publication(targets, Retry::RetryTransient)
        .unwrap()
        .approve(&mut book)
        .unwrap();
    let mut app = Fixture::start(book).await;
    app.advance().await;
    let (_, late) = timeout(LIMIT, async {
        tokio::join!(first.write(KIND, true), app.session.profile.next())
    })
    .await
    .unwrap();
    app.session.settings.fail_write_after(0);
    let failed = app.nostr(NostrEdit::Remove { index: 0 }).await;
    assert!(
        matches!(failed.last(),Some(UiCommand::SettingsError(message)) if message.contains("withdrawn") && message.contains("save Nostr"))
    );
    assert_eq!(app.session.settings_revision, SettingsRevision::default());
    assert!(app.session.settings.settings().nostr().can_publish(&a));
    app.session.handle_profile_event(late).unwrap();
    timeout(LIMIT, async {
        tokio::join!(second.write(KIND, true), app.advance())
    })
    .await
    .unwrap();
    let status = app.view().publication.unwrap();
    // SQLite orders by URL, independently of ephemeral port allocation.
    let withdrawn = |status: Status| {
        assert_eq!(status.targets.len(), 2);
        status
            .targets
            .into_iter()
            .find(|row| row.relay == a)
            .unwrap()
    };
    let retained = status.targets.iter().find(|row| row.relay == b).unwrap();
    assert_eq!(retained.outcome, Outcome::Accepted);
    let removed = withdrawn(status);
    assert!(!removed.enabled);
    assert_ne!(removed.outcome, Outcome::Accepted);
    assert!(removed.due.is_none());
    app.nostr(NostrEdit::Remove { index: 0 }).await;
    app.nostr(NostrEdit::Add(a.as_str().into())).await;
    app.nostr(NostrEdit::Publish {
        index: 1,
        enabled: true,
    })
    .await;
    assert!(!withdrawn(app.view().publication.unwrap()).enabled);
    app.close().await;
    let mut app = Fixture::start(open(&home)).await;
    app.advance().await;
    assert!(app.session.profile.sending.is_empty());
    assert!(!withdrawn(app.view().publication.unwrap()).enabled);
    assert!(
        timeout(Duration::from_millis(25), first.listener.accept())
            .await
            .is_err()
    );
    app.close().await;
}

#[tokio::test]
async fn temporary_direct_recovery_allows_discovery_edits_and_blocks_both_after_divergence() {
    use crate::tui::TransportMode;
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    configure(&mut book, &[]);
    let mut app = Fixture::direct(book, IrohPathMode::Auto).await;
    let endpoint = app.session.transport.endpoint().clone();
    let updated = app
        .nostr(NostrEdit::Add("ws://127.0.0.1:7777".into()))
        .await;
    assert!(matches!(updated.last(),Some(UiCommand::SettingsApplied {
        transport_mode:TransportMode::Temporary {active:IrohPathMode::DirectOnly, saved:IrohPathMode::Auto}, relays,..
    }) if relays.is_empty()));
    let file = app.session.settings.config_path().to_owned();
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"# changed").unwrap();
    let blocked = app
        .nostr(NostrEdit::Search {
            index: 0,
            enabled: true,
        })
        .await;
    assert!(matches!(
        blocked.last(),
        Some(UiCommand::SettingsBlocked(_))
    ));
    std::fs::write(&file, &bytes).unwrap();
    let blocked = app
        .iroh(IrohEdit::Add("https://relay.example.test".into()))
        .await;
    assert!(matches!(
        blocked.last(),
        Some(UiCommand::SettingsBlocked(_))
    ));
    assert_eq!(std::fs::read(file).unwrap(), bytes);
    assert!(!endpoint.is_closed());
    app.close().await;
}

#[tokio::test]
async fn externally_changed_settings_pause_retries_through_profile_refresh_and_allow_stop() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (_server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    configure(&mut book, std::slice::from_ref(&relay));
    book.review_publication(vec![relay], Retry::RetryTransient)
        .unwrap()
        .approve(&mut book)
        .unwrap();
    let mut app = Fixture::start(book).await;
    std::fs::write(app.session.settings.config_path(), b"# external change").unwrap();
    app.advance().await;
    assert!(matches!(
        app.commands.try_recv(),
        Ok(UiCommand::SettingsBlocked(_))
    ));
    assert!(app.session.profile.wake.is_none());
    app.action(Copy(RequestId(1)));
    assert!(
        matches!(app.updates().as_slice(), [Snapshot(view), Copied(_)]
        if view.publication_pause == Some(SETTINGS_PAUSE)
            && view.publication.as_ref().unwrap().targets[0].due.is_some())
    );
    assert!(app.session.profile.wake.is_none());
    assert!(app.session.profile.sending.is_empty());
    app.action(Stop(RequestId(2), Kind::Roster));
    assert!(
        matches!(app.updates().as_slice(), [Snapshot(view), Stopped(_)]
        if view.publication.is_none() && view.publication_pause == Some(SETTINGS_PAUSE))
    );
    app.close().await;
}

#[tokio::test]
async fn search_and_profile_refresh_cannot_resume_a_failed_reservation() {
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let (server, relay) = LocalRelay::start(book.current().unwrap().local.account()).await;
    configure(&mut book, std::slice::from_ref(&relay));
    book.review_publication(vec![relay.clone()], Retry::RetryTransient)
        .unwrap()
        .approve(&mut book)
        .unwrap();
    // Keep an earlier round alive just long enough to reject the startup reservation.
    let outstanding = book.reserve_publication().unwrap();
    assert_eq!(outstanding.len(), 1);
    let mut app = Fixture::start(book).await;
    app.advance().await;
    drop(outstanding);
    assert!(app.commands.try_iter().any(
        |message| matches!(message, UiCommand::ShowStatus(text) if text == RESERVATION_FAILED)
    ));
    let saved = app
        .nostr(NostrEdit::Search {
            index: 0,
            enabled: true,
        })
        .await;
    assert!(matches!(
        saved.last(),
        Some(UiCommand::SettingsApplied { .. })
    ));
    assert!(saved.iter().any(
        |message| matches!(message, UiCommand::Profile(Snapshot(view))
            if view.publication_pause == Some(RESERVATION_FAILED)
                && view.publication.as_ref().unwrap().targets[0].due.is_some()
        )
    ));
    assert!(app.session.profile.wake.is_none());
    app.action(ReviewPublication(
        PublishId(RequestId(1)),
        devices(vec![relay], Retry::Once),
        vec![],
    ));
    assert!(matches!(
        app.updates().last(),
        Some(Failed(_, RESERVATION_FAILED))
    ));
    assert!(app.session.profile.wake.is_none());
    app.session.handle_profile_event(Event::Wake).unwrap();
    assert!(app.session.profile.sending.is_empty());
    assert!(
        timeout(Duration::from_millis(25), server.listener.accept())
            .await
            .is_err()
    );
    app.action(Stop(RequestId(2), Kind::Roster));
    assert!(matches!(app.updates().last(), Some(Stopped(_))));
    app.close().await;
}

#[tokio::test]
async fn removing_live_submission_cancels_socket_and_retry_even_after_deadline() {
    use futures_util::StreamExt;
    let home = tempfile::tempdir().unwrap();
    let mut book = open(&home);
    let account = book.current().unwrap().local.account();
    let (server, relay) = LocalRelay::start(account).await;
    configure(&mut book, std::slice::from_ref(&relay));
    book.review_publication(vec![relay], Retry::RetryTransient)
        .unwrap()
        .approve(&mut book)
        .unwrap();
    let mut app = Fixture::start(book).await;
    app.advance().await;
    let (mut socket, request) = timeout(LIMIT, server.request()).await.unwrap();
    assert_eq!(request[0], "EVENT");
    app.nostr(NostrEdit::Search {
        index: 0,
        enabled: true,
    })
    .await;
    assert!(app.view().publication.unwrap().targets[0].enabled);
    let removed = app.nostr(NostrEdit::Remove { index: 0 }).await;
    assert!(
        matches!(removed.last(),Some(UiCommand::SettingsApplied {warning: Some(message), nostr, ..})
            if nostr.rows().is_empty() && message.contains("withdrawn"))
    );
    app.advance().await;
    assert!(!matches!(
        timeout(LIMIT, socket.next()).await.unwrap(),
        Some(Ok(_))
    ));
    let status = app.view().publication.unwrap();
    assert!(!status.targets[0].enabled);
    assert!(status.targets[0].due.is_none());
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(60)).await;
    assert!(
        timeout(Duration::from_secs(1), app.session.profile.next())
            .await
            .is_err()
    );
    tokio::time::resume();
    assert!(
        timeout(Duration::from_millis(25), server.listener.accept())
            .await
            .is_err()
    );
    app.close().await;
}
