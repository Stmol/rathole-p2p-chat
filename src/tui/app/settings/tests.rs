use super::*;
use crate::{
    domain::nostr::NostrRow,
    tui::{
        RelayView, UiCommand,
        app::form_tests::{frame, keys},
    },
};
use crossterm::event::KeyCode::*;

fn apply(app: &mut TuiApp, nostr: NostrPolicy) {
    app.apply_command(UiCommand::SettingsApplied {
        revision: app.data.settings_revision.next(),
        relays: app.data.relays.clone(),
        nostr,
        transport_mode: app.data.transport_mode,
    });
}

fn confirm(app: &mut TuiApp) -> UiEffect {
    assert!(app.take_effect().is_none());
    keys(app, &[PageDown, PageDown, Char('y')]);
    app.take_effect().expect("visible confirmation")
}

#[test]
fn discovery_changes_are_independent_and_only_confirmed_rows_are_rendered() {
    let mut app = TuiApp::demo();
    app.data.nostr = NostrPolicy::new(1, vec![]).unwrap();
    keys(&mut app, &[Char('2'), Char('n')]);
    assert!(frame(&mut app, 40, 12).contains("No search relays"));
    keys(&mut app, &[Char('s'), Char('p'), Char('r'), Char('a')]);
    let url = "wss://user.example.org";
    app.update(Action::Paste(url.into()));
    keys(&mut app, &[Enter]);
    assert!(frame(&mut app, 40, 12).contains("Search off · Publish off"));
    let revision = app.data.settings_revision;
    assert_eq!(
        confirm(&mut app),
        UiEffect::EditNostr {
            revision,
            edit: NostrEdit::Add(url.into())
        }
    );
    assert!(app.data.nostr.rows().is_empty());
    assert!(!frame(&mut app, 120, 24).contains("preferences saved"));
    let mut rows = NostrPolicy::shipped().rows().to_vec();
    let index = rows.len();
    rows.push(NostrRow::new(url, RelaySource::User, false, false).unwrap());
    apply(&mut app, NostrPolicy::new(1, rows.clone()).unwrap());
    assert!(frame(&mut app, 80, 20).contains("Nostr preferences saved"));
    for (key, edit) in [
        (
            's',
            NostrEdit::Search {
                index,
                enabled: true,
            },
        ),
        (
            'p',
            NostrEdit::Publish {
                index,
                enabled: true,
            },
        ),
        ('r', NostrEdit::Remove { index }),
    ] {
        keys(&mut app, &[Char('n'), Char('r')]);
        assert!(frame(&mut app, 40, 12).contains("Nostr discovery"));
        keys(&mut app, &[BackTab, Char(key)]);
        let revision = app.data.settings_revision;
        assert_eq!(confirm(&mut app), UiEffect::EditNostr { revision, edit });
        assert_eq!(app.data.nostr.rows(), rows);
        match key {
            's' => rows[index].search = true,
            'p' => rows[index].publish = true,
            _ => {
                rows.remove(index);
            }
        }
        apply(&mut app, NostrPolicy::new(1, rows.clone()).unwrap());
    }
}

#[test]
fn masked_drafts_reject_empty_unsafe_and_routed_inputs_without_echoing_them() {
    assert_eq!(format!("{:?}", Action::InsertChar('Ω')), "InsertChar(..)");
    for (network, open) in [
        ("Iroh", vec![Char('2'), Char('x'), Down, Down, Down, Enter]),
        ("Nostr", vec![Char('2'), Char('n'), Char('a')]),
    ] {
        let mut app = TuiApp::demo();
        for input in [
            "",
            "not a relay",
            "wss://token@example.org",
            "wss://example.org?token",
            "wss://example.org#token",
            "wss://example.org/\x1btoken",
            "nsec1token",
        ] {
            keys(&mut app, &open);
            let paste = Action::Paste(input.into());
            assert_eq!(format!("{paste:?}"), "Paste(..)");
            app.update(paste);
            for key in [None, Some(Enter), Some(Char('y'))] {
                if let Some(key) = key {
                    keys(&mut app, &[key]);
                }
                let text = frame(&mut app, 40, 12);
                assert!(text.contains(network));
                assert!(!text.contains("token") && !format!("{app:?}").contains("token"));
                assert!(app.take_effect().is_none());
            }
            assert!(frame(&mut app, 40, 12).contains("URL rejected"));
            keys(&mut app, &[Esc]);
        }
    }
    let mut app = TuiApp::demo();
    for input in ["wss://example.org/token", "wss://relay.primal.net"] {
        keys(&mut app, &[Char('2'), Char('n'), Char('a')]);
        app.update(Action::Paste(input.into()));
        keys(&mut app, &[Enter, Char('y')]);
        let text = frame(&mut app, 40, 12);
        assert!(text.contains("Nostr URL rejected") && !text.contains("token"));
        assert!(app.take_effect().is_none());
        keys(&mut app, &[Esc]);
    }
    app.data.nostr = NostrPolicy::new(
        1,
        (0..MAX_RELAYS)
            .map(|i| {
                NostrRow::new(
                    &format!("wss://r{i}.example.org"),
                    RelaySource::User,
                    false,
                    false,
                )
                .unwrap()
            })
            .collect(),
    )
    .unwrap();
    keys(&mut app, &[Char('n'), Char('a')]);
    assert!(frame(&mut app, 40, 12).contains("At most 8"));
}

#[test]
fn same_origin_iroh_edits_preserve_hidden_paths_and_capture_row_and_revision() {
    let mut app = TuiApp::demo();
    keys(&mut app, &[Char('2'), Char('x'), Down, Down, Down, Enter]);
    let url = "https://same.example.org/token";
    for ch in url.chars() {
        keys(&mut app, &[Char(ch)]);
        assert!(!frame(&mut app, 40, 12).contains("same.example"));
    }
    keys(&mut app, &[Enter]);
    let text = frame(&mut app, 40, 12);
    assert!(text.contains("same.example") && !text.contains("token"));
    let effect = confirm(&mut app);
    assert!(!format!("{effect:?}").contains("token"));
    assert_eq!(
        effect,
        UiEffect::EditIroh {
            revision: SettingsRevision::default(),
            edit: IrohEdit::Add(url.into())
        }
    );
    let relays = (0..2)
        .map(|id| RelayView {
            id,
            origin: "https://same.example.org".into(),
            source: RelaySource::User,
            enabled: true,
        })
        .collect();
    let revision = app.data.settings_revision.next();
    app.apply_command(UiCommand::SettingsApplied {
        revision,
        relays,
        nostr: app.data.nostr.clone(),
        transport_mode: app.data.transport_mode,
    });
    let text = frame(&mut app, 80, 15);
    assert!(
        text.contains("#1 same") && text.contains("#2 same"),
        "{text}"
    );
    keys(
        &mut app,
        &[Down, Char('x'), Down, Down, Down, Down, Down, Enter],
    );
    assert!(frame(&mut app, 40, 12).contains("Remove relay #2"));
    assert_eq!(
        confirm(&mut app),
        UiEffect::EditIroh {
            revision,
            edit: IrohEdit::Remove { index: 1 }
        }
    );
}

#[test]
fn stale_forms_dismiss_cancellation_restores_focus_and_blocking_covers_both_networks() {
    let mut app = TuiApp::demo();
    keys(&mut app, &[Char('2'), BackTab]);
    let focus = app.focus;
    for open in [
        vec![Char('x')],
        vec![Char('n'), Char('a')],
        vec![Char('n'), Char('p')],
    ] {
        keys(&mut app, &open);
        let policy = app.data.nostr.clone();
        apply(&mut app, policy);
        assert!(!app.overlay_open());
        assert!(app.take_effect().is_none());
        assert_eq!(app.focus, focus);
    }
    keys(&mut app, &[Char('n'), Char('p'), Char('y')]);
    assert!(app.take_effect().is_none(), "hidden withdrawal");
    keys(&mut app, &[Esc]);
    assert_eq!(app.focus, focus);
    keys(&mut app, &[Char('n'), Char('p')]);
    assert!(matches!(
        confirm(&mut app),
        UiEffect::EditNostr {
            edit: NostrEdit::Publish { enabled: false, .. },
            ..
        }
    ));
    app.update(Action::Quit);
    assert!(!app.should_quit);
    app.apply_command(UiCommand::SettingsError(
        "Consent withdrawn. File unchanged. Approve again.".into(),
    ));
    assert!(app.data.nostr.rows()[0].publish);
    assert!(frame(&mut app, 80, 18).contains("Consent withdrawn"));
    keys(&mut app, &[Esc, Char('n')]);
    app.apply_command(UiCommand::SettingsBlocked("External change".into()));
    for key in ['n', 'x'] {
        keys(&mut app, &[Esc, Char(key)]);
        assert!(frame(&mut app, 120, 24).contains("Iroh and Nostr edits blocked"));
        assert!(app.take_effect().is_none());
    }
}
