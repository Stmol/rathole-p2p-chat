//! Exercise rendered keyboard paths with the same modal ownership as the event loop.
use super::{
    TuiApp, UiCommand, UiEffect,
    form_tests::{frame, keys},
};
use crate::{
    domain::{
        contact::{Alias, GrantId},
        friend::{FriendIntent, FriendUpdate},
        profile::PublicProfile,
    },
    protocol::MessageId,
    tui::{
        ContactView,
        action::Action,
        dispatch_effect,
        tests::{ENDPOINT, contact, other_account, verified_contact},
    },
};
use crossterm::event::KeyCode::*;

fn screen(app: &mut TuiApp, expected: &str) {
    let small = frame(app, 39, 11);
    assert!(small.contains("Terminal too small"), "{small}");
    assert!(!small.contains(&ENDPOINT[..6]) && !small.contains(&ENDPOINT[ENDPOINT.len() - 6..]));
    for (width, height) in [(120, 26), (40, 12)] {
        let text = frame(app, width, height);
        assert!(!text.chars().any(char::is_control));
        assert!(text.contains(expected), "missing {expected} in {text}");
        let compact: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
        for token in [
            ENDPOINT,
            &ENDPOINT[..6],
            &ENDPOINT[ENDPOINT.len() - 6..],
            "Copy device ID",
            "Copy my ID",
            "My identity",
            "Add contact",
        ] {
            assert!(!text.contains(token) && !compact.contains(token), "{text}");
        }
    }
}

#[test]
fn notices_and_confirmation_follow_the_target_across_selection_and_replacement() {
    let mut app = TuiApp::demo();
    let row = verified_contact(8);
    let id = row.id();
    let account = row.account_id.unwrap();
    let named = row.with_profile(Some(Alias::new("Amy".into()).unwrap()), None);
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(1), named.clone()]));
    app.apply_command(UiCommand::ContactStatus(id, "Partial coverage".into()));
    screen(&mut app, "Amy · Partial coverage");
    let alias = ContactView::new(
        id,
        Some(Alias::new("My friend".into()).unwrap()),
        Some(account),
        named.devices,
        false,
    )
    .with_profile(Some(Alias::new("Changed".into()).unwrap()), None);
    app.apply_command(UiCommand::ContactsReplaced(vec![alias.clone(), contact(1)]));
    assert_eq!(app.active_id(), Some(contact(1).id()));
    screen(&mut app, "My friend · Partial coverage");
    keys(&mut app, &[Up, Char('x'), Down, Down, Down, Enter, Down]);
    screen(&mut app, "#8 · My friend");
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(1), alias]));
    screen(&mut app, "#8 · My friend");
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(1)]));
    assert!(!app.overlay_open());
    screen(&mut app, "Contact changed. Reopen menu");
    keys(&mut app, &[Enter]);
    assert!(app.take_effect().is_none());
    app.apply_command(UiCommand::ContactStatus(
        id,
        "Device permission changed".into(),
    ));
    screen(&mut app, "Contact #8 · Device permission changed");
}

#[test]
fn rejected_contact_actions_keep_their_target_when_the_queue_is_full_or_closed() {
    let mut app = TuiApp::demo();
    let target = verified_contact(8).with_profile(Some(Alias::new("Amy".into()).unwrap()), None);
    let grant = target.devices[0].grant;
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(1), target]));
    assert_eq!(app.active_id(), Some(contact(1).id()));
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    tx.try_send(UiEffect::RetryContact(contact(1).devices[0].grant))
        .unwrap();
    for reason in ["busy, retry", "channel closed"] {
        for (effect, operation) in [
            (UiEffect::RemoveContact(grant.contact), "Remove contact"),
            (UiEffect::RemoveDevice(grant), "Remove device"),
            (UiEffect::RetryContact(grant), "Reconnect"),
        ] {
            app.pending_effect = Some(effect);
            dispatch_effect(&mut app, &tx);
            let text = frame(&mut app, 40, 12);
            let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                words.contains(&format!("Amy · {operation} failed: {reason}")),
                "{words}"
            );
        }
        rx.close();
    }
}

#[test]
fn narrow_warning_preserves_the_full_message_and_the_correct_namesake() {
    let mut app = TuiApp::demo();
    let name = Alias::new("Two friends share this very long name".into()).unwrap();
    let first = verified_contact(4).with_profile(Some(name.clone()), None);
    let row = verified_contact(5);
    let id = row.id();
    let second = ContactView::new(id, Some(name), Some(other_account()), row.devices, false);
    app.apply_command(UiCommand::ContactsReplaced(vec![first, second]));
    let warning = "Could not save name check cleanly. Verify storage and restart.";
    app.apply_command(UiCommand::ContactStatus(id, warning.into()));
    let expected = format!("{} · {warning}", app.data.contacts[1].compact_label());
    assert!(expected.contains("·yjh6w6"));
    for (width, height) in [(40, 12), (120, 26)] {
        let text = frame(&mut app, width, height);
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains(&expected), "{words}");
    }
}

#[test]
fn full_friend_key_and_copy_target_survive_a_resize_that_blocks_input() {
    use crate::tui::{
        input::action_for_event,
        ui::{self, RenderedFrame},
    };
    use crossterm::event::{Event, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = TuiApp::demo();
    let row = verified_contact(7);
    let id = row.id();
    let key = row.account_id.unwrap();
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(1), row]));
    keys(&mut app, &[Down, Char('d')]);
    for (width, height) in [(120, 26), (40, 12)] {
        keys(&mut app, &[PageUp]);
        let text = frame(&mut app, width, height);
        let compact = text.replace(['│', ' '], "");
        assert!(compact.contains(&key.npub()), "{text}");
    }
    keys(&mut app, &[Tab]);
    screen(&mut app, "Copy Nostr ID");
    let mut terminal = Terminal::new(TestBackend::new(39, 12)).unwrap();
    let mut rendered = RenderedFrame::Resize;
    terminal
        .draw(|frame| rendered = ui::render(frame, &app))
        .unwrap();
    let event = Event::Key(KeyEvent::new(Enter, KeyModifiers::NONE));
    let blocked = action_for_event(rendered.input_context(&mut app), event);
    assert_eq!(blocked, Action::Noop);
    app.update(blocked);
    assert!(app.take_effect().is_none());
    keys(&mut app, &[Enter]);
    assert!(
        matches!(app.take_effect(), Some(UiEffect::Friend(FriendIntent::Copy(_, target, copied))) if target == id && copied == key)
    );
}

#[test]
fn keyboard_paths_keep_independent_contacts_manageable_without_copy() {
    let mut app = TuiApp::demo();
    app.offer_setup(true);
    screen(&mut app, "Welcome to Rathole");
    keys(&mut app, &[Esc]);
    let row = contact(2);
    let grant = row.devices[0].grant;
    app.apply_command(UiCommand::ContactsReplaced(vec![row]));
    screen(&mut app, "Contact 2");
    assert!(frame(&mut app, 120, 26).contains("f Add friend"));
    keys(&mut app, &[BackTab]);
    screen(&mut app, "Independent #2");
    keys(&mut app, &[Tab, Char('d')]);
    screen(&mut app, "Device only");
    assert!(!frame(&mut app, 120, 26).contains("Copy Nostr ID"));
    keys(&mut app, &[Tab, Enter]);
    screen(&mut app, "Edit alias");
    keys(&mut app, &[Esc, Char('x')]);
    screen(&mut app, "Independent #2");
    keys(&mut app, &[Down, Down, Enter]);
    assert_eq!(app.take_effect(), Some(UiEffect::RetryContact(grant)));
    keys(&mut app, &[Char('x'), Down, Down, Down, Enter]);
    screen(&mut app, "Contact 2");
    keys(&mut app, &[Down, Enter]);
    assert_eq!(
        app.take_effect(),
        Some(UiEffect::RemoveContact(grant.contact))
    );
}

#[test]
fn menus_open_the_same_forms_as_shortcuts_and_refuse_device_input() {
    for menu in [true, false] {
        let mut app = TuiApp::demo();
        keys(
            &mut app,
            if menu {
                &[Char('x'), Down, Enter]
            } else {
                &[Char('p')]
            },
        );
        screen(&mut app, "Primary device");
        keys(&mut app, &[Tab, Enter]);
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        drop(rx);
        dispatch_effect(&mut app, &tx);
        screen(&mut app, "Copy npub failed: channel closed");
        keys(&mut app, &[Esc]);
        keys(
            &mut app,
            if menu {
                &[Char('x'), Enter]
            } else {
                &[Char('f')]
            },
        );
        screen(&mut app, "Add friend");
        app.update(Action::Paste(ENDPOINT.into()));
        screen(&mut app, "Hidden input");
        keys(&mut app, &[Enter]);
        let Some(UiEffect::Friend(FriendIntent::Preview(id, input))) = app.take_effect() else {
            panic!("only offline preview is allowed")
        };
        assert_eq!(input.as_str(), ENDPOINT);
        assert!(PublicProfile::parse(input.as_str()).is_err());
        app.apply_command(UiCommand::Friend(FriendUpdate::Failed(
            id,
            "Cannot preview search".into(),
            vec![],
        )));
        screen(&mut app, "Cannot preview search");
        keys(&mut app, &[Char('y'), Enter, Esc]);
        assert!(app.take_effect().is_none() && app.data.contacts.is_empty());
    }
}

#[test]
fn equal_aliases_and_reissued_grants_do_not_retarget_a_confirmation() {
    let mut app = TuiApp::demo();
    let alias = Some(Alias::new("Sam".into()).unwrap());
    let first = contact(5);
    let first = ContactView::new(first.id(), alias.clone(), None, first.devices, false);
    let second = verified_contact(8);
    let mut second = ContactView::new(second.id(), alias, second.account_id, second.devices, false);
    app.apply_command(UiCommand::ContactsReplaced(vec![
        first.clone(),
        second.clone(),
    ]));
    keys(
        &mut app,
        &[Down, Char('x'), Down, Down, Down, Down, Enter, Down],
    );
    screen(&mut app, "Primary #8");
    second.devices[0].grant.id = GrantId::new(9).unwrap();
    app.apply_command(UiCommand::ContactsReplaced(vec![second.clone(), first]));
    screen(&mut app, "Contact changed. Reopen menu");
    assert!(!app.overlay_open());
    app.update(Action::Activate);
    assert!(app.take_effect().is_none());
    keys(
        &mut app,
        &[Char('x'), Down, Down, Down, Down, Enter, Down, Enter],
    );
    assert_eq!(
        app.take_effect(),
        Some(UiEffect::RemoveDevice(second.devices[0].grant))
    );
}

#[test]
fn chat_and_settings_preserve_user_content_and_hide_generated_ids() {
    let mut app = TuiApp::demo();
    let row = contact(4);
    let id = row.id();
    app.apply_command(UiCommand::ContactsReplaced(vec![row]));
    keys(&mut app, &[Tab]);
    app.apply_command(UiCommand::IncomingMessage {
        contact_id: id,
        message_id: MessageId::new([1; 16]),
        sent_at_unix_ms: 0,
        body: "sample message\u{1b}[2J".into(),
    });
    screen(&mut app, "sample message");
    keys(&mut app, &[Char('x'), Enter]);
    screen(&mut app, "Clear this chat?");
    keys(&mut app, &[Esc, BackTab, Char('2'), Char('n')]);
    screen(&mut app, "Nostr discovery");
    keys(&mut app, &[Esc, Char('2'), Char('x')]);
    screen(&mut app, "Iroh chat");
    keys(&mut app, &[Esc, Char('1')]);
    app.apply_command(UiCommand::SettingsError(
        "Mode change failed: channel closed".into(),
    ));
    screen(&mut app, "Mode change failed: channel closed");
    keys(&mut app, &[Esc]);
    app.apply_command(UiCommand::IncomingMessage {
        contact_id: id,
        message_id: MessageId::new([2; 16]),
        sent_at_unix_ms: 0,
        body: ENDPOINT.into(),
    });
    app.update(Action::EnterInsert);
    app.update(Action::Paste(ENDPOINT.into()));
    let rendered = frame(&mut app, 180, 28);
    assert_eq!(rendered.matches(ENDPOINT).count(), 2, "{rendered}");
    app.update(Action::ExitInsert);
    keys(&mut app, &[Char('d'), Enter]);
    app.update(Action::Paste(ENDPOINT.into()));
    assert!(frame(&mut app, 120, 26).contains(ENDPOINT));
    assert!(app.take_effect().is_none());
}
