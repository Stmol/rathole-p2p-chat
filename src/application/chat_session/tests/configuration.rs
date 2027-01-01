use super::*;
use crate::storage::settings::Settings;
use std::fs;

pub(super) fn visible_settings(store: &SettingsStore) -> Settings {
    let directory = store.config_path().parent().unwrap().parent().unwrap();
    SettingsPaths::new(StorageProfile::DevFile, directory)
        .unwrap()
        .inspect()
        .unwrap()
        .1
}

struct Fixture {
    alice: SessionRuntime<MemoryContactRepository>,
    commands: std::sync::mpsc::Receiver<UiCommand>,
    effects: mpsc::Sender<UiEffect>,
    shutdown_tx: oneshot::Sender<()>,
}

impl Fixture {
    async fn start(settings: SettingsStore, temporary: Option<IrohPathMode>) -> Self {
        let (effects, effect_rx) = mpsc::channel(8);
        let (tx, commands) = std::sync::mpsc::channel();
        let (shutdown, rx) = oneshot::channel();
        let startup = ChatSessionStartup {
            secret_key: SecretKey::generate(),
            contacts: Contacts::default(),
            repository: MemoryContactRepository::default(),
            temporary_mode: temporary.is_some(),
            transport: ChatTransportConfig {
                path_mode: temporary.unwrap_or(settings.settings().mode()),
                ..Default::default()
            },
            settings,
        };
        let alice = startup.bind(effect_rx, tx, rx).await.unwrap();
        Self {
            alice,
            commands,
            effects,
            shutdown_tx: shutdown,
        }
    }
    fn settings_error(&self) -> String {
        match self.commands.try_recv().unwrap() {
            UiCommand::SettingsError(message) => message,
            other => panic!("expected settings error, got {other:?}"),
        }
    }

    fn blocked_error(&self) -> String {
        match self.commands.try_recv().unwrap() {
            UiCommand::SettingsBlocked(message) => message,
            other => panic!("expected persistent edit block, got {other:?}"),
        }
    }

    async fn shutdown_error(self) -> String {
        let session = ChatSession {
            shutdown_tx: self.shutdown_tx,
            join: tokio::spawn(self.alice.run()),
        };
        session.shutdown().await.unwrap_err().to_string()
    }

    async fn shutdown(self) {
        self.alice.transport.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn temporary_mode_can_repair_legacy_but_cannot_break_saved_auto() {
    let directory = tempfile::tempdir().unwrap();
    let legacy = "version=2\nbuilt_in_version=37\nrelays=[]";
    let legacy_path = directory.path().join("relays.toml");
    fs::write(&legacy_path, legacy).unwrap();
    let mut pair = Fixture::start(
        settings_in(directory.path()),
        Some(IrohPathMode::DirectOnly),
    )
    .await;
    let url = "https://x.example.org".to_owned();
    pair.alice
        .handle_effect(initial_iroh(IrohEdit::Add(url.clone())))
        .await
        .unwrap();
    let UiCommand::SettingsApplied {
        revision,
        relays: rows,
        ..
    } = pair.commands.try_recv().unwrap()
    else {
        panic!("missing added row")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].origin, url);
    let path = pair.alice.settings.config_path().to_owned();
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        visible_settings(&pair.alice.settings).nostr(),
        &crate::domain::nostr::NostrPolicy::shipped()
    );
    assert!(
        std::str::from_utf8(&bytes)
            .unwrap()
            .contains("built_in_version = 37")
    );
    let old = pair.alice.transport.endpoint().clone();
    pair.alice
        .edit_settings(revision, Edit::Iroh(IrohEdit::Remove { index: 0 }))
        .await
        .unwrap();
    assert!(pair.settings_error().contains("save direct-only first"));
    assert!(!old.is_closed());
    pair.alice
        .edit_settings(revision, Edit::Mode(IrohPathMode::RelayOnly))
        .await
        .unwrap();
    assert!(matches!(
        pair.commands.try_recv().unwrap(),
        UiCommand::SettingsApplied {
            transport_mode: crate::tui::TransportMode::Temporary {
                active: IrohPathMode::RelayOnly,
                saved: IrohPathMode::Auto
            },
            ..
        }
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    pair.alice
        .edit_settings(
            revision.next(),
            Edit::Iroh(IrohEdit::Add("https://y.example.org".into())),
        )
        .await
        .unwrap();
    pair.shutdown().await;
    let restart = settings_in(directory.path());
    assert_eq!(restart.settings().mode(), IrohPathMode::Auto);
    assert_eq!(restart.settings().relays().len(), 2);
    assert_eq!(restart.settings().relays()[0].url, url);
    assert_eq!(fs::read_to_string(legacy_path).unwrap(), legacy);
}

#[tokio::test]
async fn stale_bytes_block_persistent_and_temporary_edits_without_overwrite() {
    let mut pair = Fixture::start(test_settings(), Some(IrohPathMode::Auto)).await;
    let old = pair.alice.transport.endpoint().clone();
    let path = pair.alice.settings.config_path().to_owned();
    let external = format!("# edited\n{}", fs::read_to_string(&path).unwrap());
    fs::write(&path, &external).unwrap();
    pair.alice
        .handle_effect(initial_mode(IrohPathMode::RelayOnly))
        .await
        .unwrap();
    let error = pair.blocked_error();
    assert!(
        error.contains("changed externally") && error.contains("blocked"),
        "{error}"
    );
    pair.alice
        .handle_effect(initial_iroh(IrohEdit::Add("https://z.example.org".into())))
        .await
        .unwrap();
    assert_eq!(pair.blocked_error(), error);
    assert_eq!(fs::read_to_string(path).unwrap(), external);
    assert!(!old.is_closed());
    assert_eq!(pair.shutdown_error().await, error);
    assert!(old.is_closed());
}

#[tokio::test]
async fn failed_save_or_bind_preserves_live_policy_and_exact_previous_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("dev/config.toml");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let previous = "# keep\nversion=2\n[network]\nmode='auto'\n[network.iroh]\nbuilt_in_version=12\nrelays=[{url='https://x.example.org',source='user',enabled=true}]\n[network.nostr]\nbuilt_in_version=4\nrelays=[]";
    fs::write(&path, previous).unwrap();
    let mut pair = Fixture::start(settings_in(directory.path()), None).await;
    let old = pair.alice.transport.endpoint().clone();
    pair.alice.settings.fail_write_after(0);
    pair.alice.fail_bind = true;
    for reason in [
        "Could not save settings: settings write failed",
        "Previous settings restored",
    ] {
        pair.alice
            .handle_effect(initial_mode(IrohPathMode::DirectOnly))
            .await
            .unwrap();
        let error = pair.settings_error();
        assert!(error.contains(reason), "{error}");
        assert!(!old.is_closed());
        assert_eq!(pair.alice.transport_config.path_mode, IrohPathMode::Auto);
        assert!(pair.alice.blocked.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), previous);
    }
    pair.alice.fail_bind = false;
    pair.alice.settings.fail_parent_sync(1);
    pair.alice
        .handle_effect(initial_mode(IrohPathMode::DirectOnly))
        .await
        .unwrap();
    assert!(old.is_closed());
    assert!(matches!(
        pair.commands.try_recv().unwrap(),
        UiCommand::SettingsApplied {
            transport_mode: crate::tui::TransportMode::Saved(IrohPathMode::DirectOnly),
            warning: Some(message),
            ..
        } if message.contains("synced on retry")
    ));
    pair.alice
        .edit_settings(
            SettingsRevision::default().next(),
            Edit::Iroh(IrohEdit::Enable {
                index: 0,
                enabled: false,
            }),
        )
        .await
        .unwrap();
    assert!(
        matches!(pair.commands.try_recv(), Ok(UiCommand::SettingsApplied{relays:rows,..}) if !rows[0].enabled)
    );
    pair.shutdown().await;
    let restart = settings_in(directory.path());
    assert_eq!(restart.settings().mode(), IrohPathMode::DirectOnly);
    assert!(!restart.settings().relays()[0].enabled);
}

#[tokio::test]
async fn failed_restore_reports_both_errors_and_blocks_further_edits() {
    let mut pair = Fixture::start(test_settings(), None).await;
    let old = pair.alice.transport.endpoint().clone();
    pair.alice.settings.fail_write_after(1);
    pair.alice.fail_bind = true;
    pair.alice
        .handle_effect(initial_mode(IrohPathMode::DirectOnly))
        .await
        .unwrap();
    let error = pair.blocked_error();
    for detail in [
        "could not bind the Iroh chat endpoint",
        "settings write failed",
        "blocked",
        "auto remains active",
        "direct-only",
        "LAN",
    ] {
        assert!(error.contains(detail), "{error}");
    }
    assert!(!error.contains(&old.id().to_string()[..8]));
    assert!(!error.contains("injected"));
    pair.alice.fail_bind = false;
    pair.alice
        .handle_effect(initial_mode(IrohPathMode::RelayOnly))
        .await
        .unwrap();
    assert_eq!(pair.blocked_error(), error);
    assert!(!old.is_closed());
    assert_eq!(pair.alice.transport_config.path_mode, IrohPathMode::Auto);
    assert_eq!(
        visible_settings(&pair.alice.settings).mode(),
        IrohPathMode::DirectOnly
    );
    assert_eq!(pair.shutdown_error().await, error);
    assert!(old.is_closed());
}

#[tokio::test]
async fn closed_ui_cannot_hide_a_failed_rollback_during_shutdown() {
    let mut pair = connected_sessions().await;
    pair.alice
        .transport
        .abort_session_for_test(pair.bob.endpoint().id())
        .await;
    pair.alice.settings.fail_write_after(1);
    pair.alice.fail_bind = true;
    let old = pair.alice.transport.endpoint().clone();
    drop(pair.commands);
    pair.shutdown_tx.send(()).unwrap();
    // The effect is already in flight when the UI receiver goes away.
    pair.alice
        .handle_effect(initial_mode(IrohPathMode::DirectOnly))
        .await
        .unwrap();
    let error = format!("{:#}", pair.alice.run().await.unwrap_err());
    assert!(error.contains("Transport shutdown also failed"), "{error}");
    assert!(
        error.contains("could not bind the Iroh chat endpoint")
            && error.contains("settings write failed"),
        "{error}"
    );
    assert!(old.is_closed());
    pair.bob.shutdown().await.unwrap();
}

#[tokio::test]
async fn uncertain_rollback_retains_the_original_bind_failure_and_recovery() {
    let mut pair = Fixture::start(test_settings(), None).await;
    let peer = pair.alice.transport.endpoint().id().to_string();
    pair.alice.fail_bind = true;
    pair.alice.settings.fail_restore_sync();
    pair.effects
        .send(initial_mode(IrohPathMode::DirectOnly))
        .await
        .unwrap();
    let report = format!("{:#}", pair.alice.run().await.unwrap_err());
    for detail in [
        "could not bind",
        "Could not restore",
        "uncertain durability",
        "direct-only",
        "LAN",
    ] {
        assert!(report.contains(detail), "{report}");
    }
    assert!(!report.contains(&peer[..8]) && !report.contains("injected"));
}

#[tokio::test]
async fn unresolved_parent_sync_stops_session_before_rebinding() {
    let directory = tempfile::tempdir().unwrap();
    let mut pair = Fixture::start(settings_in(directory.path()), None).await;
    pair.alice.settings.fail_parent_sync(2);
    let old = pair.alice.transport.endpoint().clone();
    pair.effects
        .send(initial_mode(IrohPathMode::DirectOnly))
        .await
        .unwrap();
    let error = pair.alice.run().await.unwrap_err();
    let message = format!("{error:#}");
    assert!(
        message.contains("uncertain durability") && message.contains("Chat stopped"),
        "{message}"
    );
    assert!(pair.effects.is_closed());
    assert!(
        pair.commands
            .try_iter()
            .all(|command| !matches!(command, UiCommand::SettingsApplied { .. }))
    );
    assert!(old.is_closed());
    assert_eq!(
        settings_in(directory.path()).settings().mode(),
        IrohPathMode::DirectOnly
    );
}
