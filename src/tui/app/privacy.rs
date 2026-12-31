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
        tests::{ENDPOINT, contact, verified_contact},
    },
};
use crossterm::event::KeyCode::*;

fn screen(app: &mut TuiApp, expected: &str) {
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
    screen(&mut app, "Contact #2");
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
