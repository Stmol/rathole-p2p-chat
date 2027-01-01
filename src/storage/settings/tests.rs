use super::*;
use crate::{domain::relay::RelaySource, network::chat::IrohPathMode};

const CURRENT: &str = r#"version = 2

[network]
mode = "auto"

[network.iroh]
built_in_version = 1
relays = [
    { url = "https://use1-1.relay.n0.iroh.link.", source = "built_in", enabled = false },
    { url = "https://relay.example.org", source = "user", enabled = true }
]

[network.nostr]
built_in_version = 28
relays = [
    { url = "wss://private.local", source = "user", search = false, publish = true },
    { url = "ws://127.0.0.1:7777", source = "built_in", search = false, publish = false }
]
"#;

const LEGACY: &str = r#"version = 2
built_in_version = 73

[[relays]]
url = "https://z.test/@name"
source = "user"
enabled = true

[[relays]]
url = "wss://a.test"
source = "built_in"
enabled = false
"#;

fn paths(root: &Path) -> SettingsPaths {
    SettingsPaths::new(StorageProfile::DevFile, root).unwrap()
}

fn adopt(root: &Path) -> Result<SettingsStore> {
    paths(root).adopt(Arc::new(ProfileLock::acquire(root)?))
}

#[cfg(unix)]
#[test]
fn profiles_are_isolated() {
    // Change the environment only in a dedicated process, never across tests.
    const CHILD: &str = "RATHOLE_TEST_PROFILE_HOME";
    if let Some(home) = std::env::var_os(CHILD) {
        let home = PathBuf::from(home);
        let data = StorageProfile::DevFile.data_dir().unwrap();
        let normal_data = StorageProfile::Keychain.data_dir().unwrap();
        let normal = SettingsPaths::new(StorageProfile::Keychain, &normal_data).unwrap();
        assert_eq!(data, home.join(".config/rathole"));
        assert_eq!(
            paths(&data).config,
            home.join(".config/rathole/dev/config.toml")
        );
        assert_ne!(paths(&data).config, normal.config);
        assert_ne!(paths(&data).marker, normal.marker);
        assert_eq!(normal.legacy, normal_data.join("relays.toml"));
        #[cfg(target_os = "linux")]
        {
            let config = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".config"));
            assert_eq!(normal.config, config.join("rathole/config.toml"));
            let data = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".local/share"));
            assert_eq!(normal_data, data.join("rathole"));
        }
        #[cfg(target_os = "macos")]
        assert_eq!(
            normal.config,
            home.join("Library/Application Support/org.rathole.Rathole/config.toml")
        );
        return;
    }
    let home = tempfile::tempdir().unwrap();
    for xdg in [false, true] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, home.path())
            .env("HOME", home.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME");
        if xdg {
            command
                .env("XDG_CONFIG_HOME", home.path().join("custom-config"))
                .env("XDG_DATA_HOME", home.path().join("custom-data"));
        }
        assert!(command.status().unwrap().success());
    }
}

#[test]
fn design_example_round_trips_deterministically() {
    let path = Path::new("config.toml");
    let policy = Settings::decode(path, CURRENT.as_bytes()).unwrap();
    assert_eq!(policy.mode(), IrohPathMode::Auto);
    assert!(!policy.relays()[0].enabled);
    assert_eq!(policy.relays()[1].source, RelaySource::User);
    let bytes = policy.encode().unwrap();
    let decoded = Settings::decode(path, &bytes).unwrap();
    assert_eq!(policy, decoded);
    assert_eq!(bytes, decoded.encode().unwrap());
}

#[test]
fn invalid_schema_never_echoes_the_source() {
    let path = Path::new("bad\x1bpath/config.toml");
    for text in [
        format!("SECRET = 1\n{CURRENT}"),
        CURRENT.replace("[network]", "[network]\nSECRET = 1"),
        CURRENT.replace("[network.iroh]", "[network.iroh]\nSECRET = 1"),
        CURRENT.replace("enabled = false", "enabled = false, SECRET = 1"),
        CURRENT.replace("version = 2", "version = 9"),
        CURRENT.replace("auto", "SECRET"),
        CURRENT.replace("built_in_version = 1", "built_in_version = 256"),
        CURRENT.replace("enabled = false", "enabled = 'SECRET'"),
        CURRENT.replace("source = \"user\", ", ""),
        CURRENT.replace("user", "SECRET"),
        CURRENT.replace("\"user\"", "{ user = {} }"),
        "version = 1\nnetwork = ['auto', [1, []]]".to_owned(),
        "version = 1\n[network]\nmode = 'auto'\niroh = [1, []]".to_owned(),
        "version = 1\n[network]\nmode = 'auto'\n[network.iroh]\nbuilt_in_version = 1\nrelays = [['https://a.test', 'user', true]]".to_owned(),
        CURRENT.replace("enabled = true", "enabled = false, enabled = true"),
        CURRENT[..CURRENT.len() - 3].to_owned(),
    ] {
        let error = Settings::decode(path, text.as_bytes()).unwrap_err();
        let output = format!("{error:#?}");
        assert!(
            output.contains("config.toml")
                && !output.contains("SECRET")
                && !output.contains('\x1b'),
            "{output}"
        );
    }
    assert!(
        Settings::decode(path, &[0xff])
            .unwrap_err()
            .to_string()
            .contains("UTF-8")
    );
}

#[test]
fn disabled_and_duplicate_rows_fail_closed_without_url_text() {
    for invalid in [
        "https://SECRET@a.test",
        "https://@SECRET.test",
        "https://a.test/?SECRET",
        "https://a.test/#SECRET",
        "ftp://SECRET.test",
        "https://",
        "https://a.test/\\u001BSECRET",
        "HTTPS://RELAY.example.org:443/",
    ] {
        let text = CURRENT.replace("https://use1-1.relay.n0.iroh.link.", invalid);
        let error = Settings::decode(Path::new("config.toml"), text.as_bytes()).unwrap_err();
        let output = format!("{error:#?}");
        assert!(
            output.contains("relays[") && !output.contains("SECRET"),
            "{output}"
        );
    }
}

#[test]
fn legacy_import_preserves_revision_order_and_empty_lists() {
    for input in [LEGACY, "version = 2\nbuilt_in_version = 73\nrelays = []"] {
        let root = tempfile::tempdir().unwrap();
        let paths = paths(root.path());
        fs::write(&paths.legacy, input).unwrap();
        let (source, policy) = paths.inspect().unwrap();
        assert_eq!(source, SettingsSource::Legacy);
        assert_eq!(policy.mode(), IrohPathMode::Auto);
        if input == LEGACY {
            assert_eq!(policy.relays()[0].url, "https://z.test/@name");
            assert_eq!(policy.relays()[0].source, RelaySource::User);
            assert!(!policy.relays()[1].enabled);
        } else {
            assert!(policy.relays().is_empty());
        }
        assert!(!paths.config.exists() && !paths.marker.exists());
        let store = adopt(root.path()).unwrap();
        assert_eq!(store.settings(), &policy);
        assert_eq!(fs::read_to_string(&paths.legacy).unwrap(), input);
        assert!(
            fs::read_to_string(&paths.config)
                .unwrap()
                .contains("built_in_version = 73")
        );
    }
}

#[test]
fn invalid_legacy_is_never_repaired() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    for text in [
        LEGACY.replace("version = 2", "version = 1"),
        LEGACY.replace("enabled = true", "unknown = true"),
        LEGACY.replace("enabled = true", "enabled = true\nunknown = 1"),
        LEGACY.replace("built_in_version", "other"),
        LEGACY.replace("wss://a.test", "https://z.test/@name"),
        LEGACY.replace("wss://a.test", "wss://a.test?SECRET"),
        format!("other = 1\n{LEGACY}"),
    ] {
        fs::write(&paths.legacy, &text).unwrap();
        assert!(paths.inspect().is_err());
        assert!(adopt(root.path()).is_err());
        assert_eq!(fs::read_to_string(&paths.legacy).unwrap(), text);
        assert!(!paths.config.exists() && !paths.marker.exists());
    }
}

#[cfg(unix)]
#[test]
fn writable_policy_or_directory_blocks_inspection_live_use_and_adoption() {
    use std::os::unix::fs::PermissionsExt;
    for directory in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let store = adopt(root.path()).unwrap();
        let config = store.config_path();
        let target = if directory {
            config.parent().unwrap()
        } else {
            config
        };
        fs::set_permissions(
            target,
            fs::Permissions::from_mode(if directory { 0o770 } else { 0o602 }),
        )
        .unwrap();
        assert!(paths(root.path()).inspect().is_err());
        assert!(store.verify_current().is_err());
        drop(store);
        assert!(adopt(root.path()).is_err());
    }
}

#[cfg(unix)]
#[test]
fn links_and_nonregular_or_inaccessible_files_never_signal_absence() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    fs::create_dir(paths.config.parent().unwrap()).unwrap();
    let target = root.path().join("target");
    for path in [&paths.marker, &paths.config, &paths.legacy] {
        symlink(&target, path).unwrap();
        assert!(paths.inspect().is_err());
        fs::write(&target, b"1").unwrap();
        assert!(paths.inspect().is_err());
        fs::remove_file(path).unwrap();
        fs::hard_link(&target, path).unwrap();
        assert!(
            paths
                .inspect()
                .unwrap_err()
                .to_string()
                .contains("hard-linked")
        );
        fs::remove_file(&target).unwrap();
        fs::remove_file(path).unwrap();
        fs::create_dir(path).unwrap();
        assert!(paths.inspect().is_err());
        fs::remove_dir(path).unwrap();
        fs::write(path, b"1").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        // Privileged CI can read even chmod 000 files.
        if fs::File::open(path).is_err() {
            assert!(
                paths
                    .inspect()
                    .unwrap_err()
                    .to_string()
                    .contains("could not read")
            );
        }
        fs::remove_file(path).unwrap();
    }
    let directory = paths.config.parent().unwrap();
    fs::remove_dir(directory).unwrap();
    symlink(root.path(), directory).unwrap();
    assert!(paths.inspect().is_err());
    assert!(adopt(root.path()).is_err());
    assert!(!root.path().join("config.toml").exists());
}

#[test]
fn interrupted_adoption_always_prefers_existing_settings() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    assert_eq!(paths.inspect().unwrap().0, SettingsSource::Defaults);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    fs::write(&paths.legacy, LEGACY).unwrap();
    fs::create_dir(paths.config.parent().unwrap()).unwrap();
    fs::write(&paths.config, CURRENT).unwrap();
    let (source, expected) = paths.inspect().unwrap();
    assert_eq!(source, SettingsSource::Current);
    assert!(!paths.marker.exists());
    assert_eq!(adopt(root.path()).unwrap().settings(), &expected);
    assert_eq!(fs::read(&paths.marker).unwrap(), INITIALIZED);
    fs::write(&paths.legacy, b"invalid").unwrap();
    assert_eq!(adopt(root.path()).unwrap().settings(), &expected);
    assert_eq!(fs::read_to_string(&paths.config).unwrap(), CURRENT);
    fs::write(&paths.legacy, LEGACY).unwrap();
    fs::remove_file(&paths.config).unwrap();
    assert!(paths.inspect().is_err());
    assert!(adopt(root.path()).is_err());
    assert!(!paths.config.exists());
}

#[test]
fn oversized_marker_with_valid_prefix_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    fs::write(&paths.marker, INITIALIZED).unwrap();
    let marker = fs::File::options().write(true).open(&paths.marker).unwrap();
    marker.set_len(1024 * 1024).unwrap();
    assert!(
        paths
            .inspect()
            .unwrap_err()
            .to_string()
            .contains("invalid initialization marker")
    );
    assert!(adopt(root.path()).is_err());
    assert!(!paths.config.exists());
}

#[cfg(unix)]
#[test]
fn interrupted_directory_creation_must_be_synced_before_separate_marker() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let parent = root.path().join("xdg");
    let directory = parent.join("rathole");
    fs::create_dir_all(&directory).unwrap();
    let retry = || {
        let mut settings = paths(&data);
        settings.config = directory.join("config.toml");
        settings.adopt(Arc::new(ProfileLock::acquire(&data).unwrap()))
    };
    // Traversal works, but opening the parent for fsync requires read access.
    let restrict = || fs::set_permissions(&parent, fs::Permissions::from_mode(0o100)).unwrap();
    let allow = || fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    restrict();
    if fs::File::open(&parent).is_err() {
        for _ in 0..2 {
            let Err(error) = retry() else {
                panic!("marker committed before directory sync")
            };
            assert!(
                error.to_string().contains("parent of settings directory"),
                "{error:#}"
            );
            assert!(directory.join("config.toml").exists());
            assert!(!paths(&data).marker.exists());
        }
    }
    allow();
    drop(retry().unwrap());
    assert_eq!(fs::read(paths(&data).marker).unwrap(), INITIALIZED);
    restrict();
    drop(retry().unwrap());
    allow();
}

#[test]
fn damaged_marker_stops_adoption_before_writes() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    fs::write(&paths.legacy, LEGACY).unwrap();
    for bytes in [b"".as_slice(), b"1\n", b"2", &[0xff]] {
        fs::write(&paths.marker, bytes).unwrap();
        for present in [false, true] {
            if present {
                fs::create_dir_all(paths.config.parent().unwrap()).unwrap();
                fs::write(&paths.config, CURRENT).unwrap();
            }
            assert!(paths.inspect().is_err());
            assert!(adopt(root.path()).is_err());
            assert_eq!(fs::read(&paths.marker).unwrap(), bytes);
            assert_eq!(fs::read_to_string(&paths.legacy).unwrap(), LEGACY);
            if present {
                assert_eq!(fs::read_to_string(&paths.config).unwrap(), CURRENT);
                fs::remove_file(&paths.config).unwrap();
            } else {
                assert!(!paths.config.exists());
            }
        }
    }
}

#[test]
fn fresh_authority_is_private_and_exclusive() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    let store = adopt(root.path()).unwrap();
    assert_eq!(store.settings(), &Settings::shipped().unwrap());
    assert!(adopt(root.path()).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (path, expected) in [
            (paths.config.parent().unwrap(), 0o700),
            (&paths.config, 0o600),
            (&paths.marker, 0o600),
        ] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                expected
            );
        }
    }
    drop(store);
    assert!(adopt(root.path()).is_ok());
}

#[test]
fn rollback_restores_exact_bytes_and_refuses_external_edits() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    fs::create_dir(paths.config.parent().unwrap()).unwrap();
    let original = format!("# custom formatting\n{CURRENT}");
    fs::write(&paths.config, &original).unwrap();
    let mut store = adopt(root.path()).unwrap();
    let candidate = store
        .settings()
        .with_policy(IrohPathMode::DirectOnly, vec![])
        .unwrap();
    let (previous, _) = store.save(candidate.clone()).unwrap();
    assert!(store.settings().nostr().search().relays().is_empty());
    assert_eq!(store.settings().nostr().built_in_version, 28);
    assert_eq!(paths.inspect().unwrap().1.nostr(), store.settings().nostr());
    store.restore(previous).unwrap();
    assert_eq!(fs::read_to_string(&paths.config).unwrap(), original);
    let (previous, _) = store.save(candidate).unwrap();
    fs::write(&paths.config, CURRENT).unwrap();
    assert!(store.restore(previous).unwrap_err().is::<StaleSettings>());
    assert_eq!(fs::read_to_string(&paths.config).unwrap(), CURRENT);
    fs::write(&paths.config, store.settings().encode().unwrap()).unwrap();
    fs::remove_file(&paths.marker).unwrap();
    assert!(store.verify_current().unwrap_err().is::<StaleSettings>());
}

#[test]
fn v1_preview_preserves_bytes_and_upgrade_resumes_with_or_without_marker() {
    for initialized in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let paths = paths(root.path());
        fs::create_dir(paths.config.parent().unwrap()).unwrap();
        let input = "version=1\n[network]\nmode='direct-only'\n[network.iroh]\nbuilt_in_version=81\nrelays=[]";
        fs::write(&paths.config, input).unwrap();
        fs::write(&paths.legacy, "broken").unwrap();
        if initialized {
            fs::write(&paths.marker, INITIALIZED).unwrap();
        }
        let (source, preview) = paths.inspect().unwrap();
        assert_eq!(source, SettingsSource::VersionOne);
        assert_eq!(preview.mode(), IrohPathMode::DirectOnly);
        assert!(preview.relays().is_empty());
        assert_eq!(preview.nostr(), Settings::shipped().unwrap().nostr());
        assert_eq!(fs::read_to_string(&paths.config).unwrap(), input);
        assert_eq!(paths.marker.exists(), initialized);
        assert_eq!(adopt(root.path()).unwrap().settings(), &preview);
        let bytes = fs::read(&paths.config).unwrap();
        assert_eq!(bytes, preview.encode().unwrap());
        assert_eq!(paths.inspect().unwrap().0, SettingsSource::Current);
        assert_eq!(adopt(root.path()).unwrap().settings(), &preview);
        assert_eq!(fs::read(paths.config).unwrap(), bytes);
    }
}

#[test]
fn empty_discovery_is_authoritative_and_malformed_disabled_rows_are_rejected() {
    let path = Path::new("config.toml");
    let (transport, _) = CURRENT.split_once("[network.nostr]").unwrap();
    let empty = format!("{transport}[network.nostr]\nbuilt_in_version=0\nrelays=[]");
    let settings = Settings::decode(path, empty.as_bytes()).unwrap();
    assert!(settings.nostr().rows().is_empty());
    assert_eq!(
        settings,
        Settings::decode(path, &settings.encode().unwrap()).unwrap()
    );
    for text in [
        transport.to_owned(),
        CURRENT.replacen("version = 2", "version = 1", 1),
        CURRENT.replace("search = false,", ""),
        CURRENT.replace("publish = true", "publish = 1"),
        CURRENT.replace("publish = true", "publish = true, SECRET = true"),
        CURRENT.replace("built_in_version = 28", "built_in_version = -1"),
        CURRENT.replace("wss://private.local", "wss://private.local/?SECRET"),
        CURRENT.replace("wss://private.local", "wss://@SECRET.local"),
        CURRENT.replace("wss://private.local", "wss://private.local/SECRET/.."),
        CURRENT.replace("ws://127.0.0.1:7777", "wss://PRIVATE.local:443/"),
        CURRENT.replace("ws://127.0.0.1:7777", "ws://SECRET.local"),
        format!(
            "{transport}[network.nostr]\nbuilt_in_version=0\nrelays=[['wss://SECRET.local','user',false,false]]"
        ),
    ] {
        let error = Settings::decode_versioned(path, text.as_bytes()).unwrap_err();
        let diagnostic = format!("{error:#?}");
        assert!(
            diagnostic.contains("config.toml") && !diagnostic.contains("SECRET"),
            "{diagnostic}"
        );
    }
}
