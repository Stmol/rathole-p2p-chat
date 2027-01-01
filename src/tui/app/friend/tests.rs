use super::*;
use crate::{
    domain::{
        contact::{ApprovalAction, ApprovalPreview, Permission, ReviewedDevice},
        friend::{Address, Destinations},
        nostr::{Relay, RelayHint},
        profile::{PublicIdFormat, PublicProfile},
    },
    tui::{
        ContactView, UiCommand,
        app::form_tests::{frame, keys},
        input::action_for_event,
        tests::{account_id, contact, other_account},
    },
};
use crossterm::event::{Event, KeyCode::*, KeyEvent, KeyModifiers};

mod names;

fn apply(app: &mut TuiApp, update: FriendUpdate) {
    app.apply_command(UiCommand::Friend(update));
}
fn intent(app: &mut TuiApp) -> FriendIntent {
    let Some(UiEffect::Friend(effect)) = app.take_effect() else {
        panic!("expected a friend effect")
    };
    effect
}
fn prepare(app: &mut TuiApp, text: &str) -> FriendId {
    keys(app, &[Char('f')]);
    app.update(action_for_event(
        Some(app.input_context()),
        Event::Paste(text.into()),
    ));
    let rendered = frame(app, 40, 12);
    assert!(!rendered.contains(text));
    keys(app, &[Enter]);
    let FriendIntent::Preview(id, input) = intent(app) else {
        panic!("expected offline preview")
    };
    assert_eq!(input.as_str(), text);
    assert!(!format!("{input:?}").contains(text));
    id
}
fn destinations(name: Option<&str>) -> Destinations {
    Destinations {
        mode: if name.is_some() {
            LookupMode::Address
        } else {
            LookupMode::Direct(PublicIdFormat::Npub)
        },
        account: name.is_none().then(account_id),
        name: name.map(String::from),
        configured: vec![Relay::saved("wss://source.example.org").unwrap()],
        hints: vec![],
    }
}
fn preview(action: ApprovalAction, name: Option<&str>) -> ApprovalPreview {
    ApprovalPreview {
        action,
        name: name.map(String::from),
        public_name: None,
        account: account_id(),
        revision: 3,
        expires_at: 2_000_000_000,
        devices: vec![ReviewedDevice {
            label: "Device 1".into(),
            primary: true,
            permission: Permission::Gain,
        }],
    }
}

#[test]
fn unsafe_entry_is_masked_and_discarded_until_reopened() {
    for typed in [true, false] {
        let mut app = TuiApp::demo();
        keys(&mut app, &[Char('f')]);
        for fragment in ["NSEC", "1", "trailing"] {
            if typed {
                for ch in fragment.chars() {
                    keys(&mut app, &[Char(ch)]);
                }
            } else {
                app.update(action_for_event(
                    Some(app.input_context()),
                    Event::Paste(fragment.into()),
                ));
            }
            assert!(!frame(&mut app, 40, 12).contains(fragment));
            assert!(!format!("{app:?}").contains(fragment) || fragment == "1");
        }
        keys(&mut app, &[Enter]);
        assert!(app.take_effect().is_none());
        assert!(frame(&mut app, 40, 12).contains("unsafe input discarded"));
        keys(&mut app, &[Esc]);
        let id = prepare(&mut app, "malformed");
        apply(
            &mut app,
            FriendUpdate::Failed(id, "Cannot preview search".into(), vec![]),
        );
        assert!(frame(&mut app, 40, 12).contains("Cannot preview search"));
        keys(&mut app, &[Enter]);
        assert!(app.take_effect().is_none());
    }
}

#[test]
fn direct_previews_name_the_supplied_format_even_without_extra_relay_choices() {
    use nostr::nips::nip19::{Nip19Profile, ToBech32};
    let mut app = TuiApp::demo();
    let key = account_id();
    let public = nostr::key::PublicKey::from_hex(&key.hex()).unwrap();
    let bare = Nip19Profile::new(public, []).to_bech32().unwrap();
    for (input, format, title) in [
        (key.npub(), PublicIdFormat::Npub, "Direct lookup · npub"),
        (bare, PublicIdFormat::Nprofile, "Direct lookup · nprofile"),
    ] {
        let id = prepare(&mut app, &input);
        let mut dest = destinations(None);
        dest.mode = LookupMode::Direct(format);
        apply(&mut app, FriendUpdate::Destinations(id, dest));
        for (width, height) in [(120, 26), (40, 12)] {
            let view = frame(&mut app, width, height);
            assert!(view.contains(title) && !view.contains("Extra hints"));
            assert!(view.replace(['│', ' '], "").contains(&key.npub()));
        }
        keys(&mut app, &[PageDown]);
        let view = frame(&mut app, 40, 12);
        assert!(view.contains("Configured search relays"));
        assert!(view.contains("wss://source.example.org/") && view.contains("Enter Search"));
        assert!(app.take_effect().is_none());
        keys(&mut app, &[Esc]);
        assert_eq!(intent(&mut app), FriendIntent::Cancel(id));
    }
}

#[test]
fn hints_start_unchecked_and_a_cancelled_search_cannot_replace_the_new_one() {
    let mut app = TuiApp::demo();
    let hint = RelayHint::parse("wss://extra.example.org/").unwrap();
    let profile = PublicProfile::selected(account_id(), std::slice::from_ref(&hint))
        .unwrap()
        .encode()
        .unwrap();
    let id = prepare(&mut app, &profile);
    let mut dest = destinations(None);
    dest.mode = LookupMode::Direct(PublicIdFormat::Nprofile);
    dest.hints.push(hint.clone());
    dest.configured.clear();
    apply(&mut app, FriendUpdate::Destinations(id, dest.clone()));
    let initial = frame(&mut app, 120, 24);
    assert!(initial.contains("1 [ ] wss://extra") && initial.contains("No relay selected"));
    keys(&mut app, &[PageDown, Enter]);
    assert!(app.take_effect().is_none());
    keys(&mut app, &[Char('1'), PageDown, Enter]);
    assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![hint]));
    keys(&mut app, &[Char('f')]);
    let (effects, mut queued) = tokio::sync::mpsc::channel(2);
    effects
        .try_send(UiEffect::RetryContact(contact(2).devices[0].grant))
        .unwrap();
    assert!(app.friend_needs_cancel());
    app.pending_effect = Some(UiEffect::RetryContact(contact(3).devices[0].grant));
    crate::tui::dispatch_effect(&mut app, &effects);
    assert_eq!(effects.capacity(), 1);
    keys(&mut app, &[Char('f'), Esc]);
    crate::tui::dispatch_effect(&mut app, &effects);
    assert!(matches!(queued.try_recv(), Ok(UiEffect::RetryContact(_))));
    assert_eq!(
        queued.try_recv().unwrap(),
        UiEffect::Friend(FriendIntent::Cancel(id))
    );
    let next = prepare(&mut app, &profile);
    assert!(next > id);
    apply(&mut app, FriendUpdate::Destinations(next, dest));
    apply(
        &mut app,
        FriendUpdate::Review(id, preview(ApprovalAction::Add, None), vec![]),
    );
    assert!(frame(&mut app, 120, 24).contains("1 [ ] wss://extra"));
    keys(&mut app, &[Char('y')]);
    assert!(app.take_effect().is_none());
}

#[test]
fn background_search_preserves_chat_focus_and_draft_during_outage() {
    let mut app = TuiApp::demo();
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(2)]));
    keys(&mut app, &[Tab, Char('i'), Char('A'), Esc]);
    let id = prepare(&mut app, &account_id().npub());
    apply(&mut app, FriendUpdate::Destinations(id, destinations(None)));
    keys(&mut app, &[PageDown, Enter, Char('f')]);
    assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
    keys(&mut app, &[Char('i'), Char('B')]);
    apply(
        &mut app,
        FriendUpdate::Failed(
            id,
            "Search relays unavailable".into(),
            vec!["source · invalid signature".into()],
        ),
    );
    assert!(!app.overlay_open());
    assert!(frame(&mut app, 80, 16).contains("Esc Normal"));
    keys(&mut app, &[Char('C'), Esc, Char('2'), Char('d'), Char('f')]);
    assert!(!app.overlay_open());
    let relays = frame(&mut app, 80, 16);
    assert!(relays.contains("n Nostr") && !relays.contains("f Open"));
    keys(&mut app, &[Char('1')]);
    assert!(frame(&mut app, 80, 16).contains("f Open"));
    keys(&mut app, &[Char('f')]);
    let text = frame(&mut app, 40, 12);
    assert!(text.contains("Search relays unavailable") && text.contains("invalid signature"));
    keys(&mut app, &[Esc]);
    assert_eq!(app.focus, crate::tui::action::Panel::Chat);
    assert_eq!(app.chat_props().draft, "ABC");
}

#[test]
fn independent_name_check_is_explicit_and_never_reused_after_expiry() {
    let mut app = TuiApp::demo();
    let name = "amy@example.org";
    for attempt in 0..2 {
        let id = prepare(&mut app, name);
        apply(
            &mut app,
            FriendUpdate::Destinations(id, destinations(Some(name))),
        );
        assert!(frame(&mut app, 40, 12).contains("HTTPS · amy@example.org"));
        let destinations = frame(&mut app, 120, 26);
        assert!(destinations.contains("Verify NIP-05 address"));
        assert!(destinations.contains("address domain receives the local name"));
        assert!(destinations.contains("wss://source.example.org/"));
        assert!(destinations.contains("public name and devices"));
        assert!(destinations.contains("without device approval"));
        keys(&mut app, &[PageDown, Enter]);
        assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
        let mut review = preview(ApprovalAction::Add, Some(name));
        review.public_name = Some(Alias::new("other@example.org".into()).unwrap());
        apply(&mut app, FriendUpdate::Review(id, review, vec![]));
        let review = frame(&mut app, 40, 12);
        assert!(review.contains("NIP-05 · Verified · amy@example.org"));
        assert!(review.contains("Public name · \"other@example.org\""));
        keys(&mut app, &[Char('v'), PageDown, PageDown, Enter, Char('y')]);
        assert!(app.take_effect().is_none());
        assert!(frame(&mut app, 40, 12).contains("v I compared"));
        app.update(action_for_event(
            Some(app.input_context()),
            Event::Key(KeyEvent::new(Char('v'), KeyModifiers::CONTROL)),
        ));
        keys(&mut app, &[Char('y')]);
        assert!(app.take_effect().is_none());
        if attempt == 1 {
            break;
        }
        keys(&mut app, &[Char('v'), Char('y'), Esc]);
        app.update(Action::Quit);
        assert!(!app.should_quit);
        assert_eq!(
            intent(&mut app),
            FriendIntent::Confirm(
                id,
                ApprovalAction::Add,
                KeyConfirmation::Compared(account_id())
            )
        );
        apply(
            &mut app,
            FriendUpdate::Failed(id, "Review expired".into(), vec![]),
        );
        assert!(frame(&mut app, 40, 12).contains("Review expired"));
        keys(&mut app, &[Char('y'), Esc]);
        assert!(app.take_effect().is_none());
    }
}

fn approved(alias: Option<&str>, address: Option<Address>) -> ContactView {
    let row = crate::tui::tests::verified_contact(2);
    ContactView::new(
        row.id(),
        alias.map(|name| Alias::new(name.into()).unwrap()),
        Some(account_id()),
        row.devices,
        false,
    )
    .with_profile(None, address)
}

#[test]
fn public_key_review_binds_link_or_update_to_the_existing_row() {
    let mut app = TuiApp::demo();
    let hint = RelayHint::parse("wss://extra.example.org/").unwrap();
    let profile = PublicProfile::selected(account_id(), std::slice::from_ref(&hint))
        .unwrap()
        .encode()
        .unwrap();
    for (row, input) in [
        (contact(2), account_id().npub()),
        (approved(None, None), profile),
    ] {
        let action = if row.account_id.is_some() {
            ApprovalAction::Update(row.id())
        } else {
            ApprovalAction::Link(row.id())
        };
        app.apply_command(UiCommand::ContactsReplaced(vec![row]));
        let id = prepare(&mut app, &input);
        let mut dest = destinations(None);
        let parsed = PublicProfile::parse(&input).unwrap();
        dest.mode = LookupMode::Direct(parsed.format());
        dest.hints = parsed.hints().to_vec();
        apply(&mut app, FriendUpdate::Destinations(id, dest));
        keys(&mut app, &[PageDown, Enter]);
        assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
        apply(
            &mut app,
            FriendUpdate::Review(id, preview(action, None), vec![]),
        );
        assert!(frame(&mut app, 40, 12).contains("Existing contact #2"));
        keys(&mut app, &[Char('y')]);
        assert!(app.take_effect().is_none());
        assert!(frame(&mut app, 39, 12).contains("Terminal too small"));
        assert_eq!(
            action_for_event(
                None,
                Event::Key(KeyEvent::new(Char('y'), KeyModifiers::NONE))
            ),
            Action::Noop
        );
        keys(&mut app, &[PageDown, PageDown, Char('y')]);
        assert_eq!(
            intent(&mut app),
            FriendIntent::Confirm(id, action, KeyConfirmation::Pinned)
        );
        apply(
            &mut app,
            FriendUpdate::Finished(id, "Approved".into(), vec![]),
        );
        keys(&mut app, &[Esc]);
    }
}

#[test]
fn inactive_account_can_be_restored_but_a_missing_live_grant_blocks_review() {
    let row = approved(None, None);
    let action = ApprovalAction::Update(row.id());
    for permission in [Permission::Restore, Permission::Keep, Permission::Lose] {
        let mut app = TuiApp::demo();
        if permission != Permission::Restore {
            app.apply_command(UiCommand::ContactsReplaced(vec![row.clone()]));
        }
        let id = prepare(&mut app, &account_id().npub());
        apply(&mut app, FriendUpdate::Destinations(id, destinations(None)));
        keys(&mut app, &[PageDown, Enter]);
        assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
        let mut review = preview(action, None);
        review.devices[0].permission = Permission::Restore;
        review.devices.push(ReviewedDevice {
            label: "Device 2".into(),
            primary: false,
            permission,
        });
        apply(&mut app, FriendUpdate::Review(id, review, vec![]));
        if permission == Permission::Restore {
            let text = frame(&mut app, 120, 24);
            assert!(
                text.contains("This contact was removed")
                    && text.contains("restore locally removed")
                    && text.contains("y Restore contact"),
                "{text}"
            );
            keys(&mut app, &[Char('y')]);
            assert!(app.take_effect().is_none());
            keys(&mut app, &[PageDown, PageDown, Char('y')]);
            assert_eq!(
                intent(&mut app),
                FriendIntent::Confirm(id, action, KeyConfirmation::Pinned)
            );
        } else {
            assert!(frame(&mut app, 120, 24).contains("y Update devices"));
            app.apply_command(UiCommand::ContactsReplaced(vec![]));
            assert!(frame(&mut app, 120, 24).contains("Contact changed"));
            keys(&mut app, &[PageDown, Char('y')]);
            assert!(app.take_effect().is_none());
        }
    }
}

#[test]
fn friend_previews_leave_room_for_escape_before_the_session_reads_the_request() {
    for open in [
        &[Char('f'), Char('a'), Enter][..],
        &[Char('d'), Tab, Tab, Enter],
        &[Char('d'), Tab, Tab, Tab, Enter],
        &[Char('d'), BackTab, Enter],
    ] {
        let mut app = TuiApp::demo();
        let row = approved(None, Some(Address::Verified("amy@example.org".into())));
        app.apply_command(UiCommand::ContactsReplaced(vec![row]));
        let (effects, mut queued) = tokio::sync::mpsc::channel(2);
        effects
            .try_send(UiEffect::RetryContact(contact(3).devices[0].grant))
            .unwrap();
        keys(&mut app, open);
        crate::tui::dispatch_effect(&mut app, &effects);
        assert!(frame(&mut app, 120, 26).contains("failed: busy, retry"));
        keys(&mut app, &[Esc]);
        assert!(app.take_effect().is_none());
        assert!(matches!(queued.try_recv(), Ok(UiEffect::RetryContact(_))));
        assert!(queued.try_recv().is_err());

        keys(&mut app, open);
        crate::tui::dispatch_effect(&mut app, &effects);
        keys(&mut app, &[Esc]);
        crate::tui::dispatch_effect(&mut app, &effects);
        let UiEffect::Friend(request) = queued.try_recv().unwrap() else {
            panic!("expected friend preview")
        };
        assert_eq!(
            queued.try_recv().unwrap(),
            UiEffect::Friend(FriendIntent::Cancel(request.id()))
        );
    }
}

#[test]
fn one_time_name_check_previews_only_the_pinned_key_and_search_relays() {
    let mut app = TuiApp::demo();
    let row = approved(None, Some(Address::Verified("amy@example.org".into())));
    let target = row.id();
    app.apply_command(UiCommand::ContactsReplaced(vec![row]));
    let mut dest = destinations(None);
    dest.mode = LookupMode::ProfileOnly;
    dest.configured
        .push(Relay::saved("wss://second.example.org").unwrap());
    app.data.profile.sources = dest.configured.clone();
    for cancel in [true, false] {
        keys(&mut app, &[Char('d'), BackTab]);
        assert!(frame(&mut app, 40, 12).contains("Check name once"));
        keys(&mut app, &[Enter]);
        let FriendIntent::RefreshName(id, contact, account) = intent(&mut app) else {
            panic!()
        };
        assert_eq!((contact, account), (target, account_id()));
        apply(&mut app, FriendUpdate::Destinations(id, dest.clone()));
        let wide = frame(&mut app, 120, 26);
        assert!(wide.contains(&account.npub()) && wide.contains("operators see your IP"));
        assert!(wide.contains("One profile check only") && !wide.contains("amy@example.org"));
        for relay in &dest.configured {
            assert!(wide.contains(relay.as_str()), "{wide}");
        }
        keys(&mut app, &[Enter]);
        assert!(app.take_effect().is_none());
        if cancel {
            keys(&mut app, &[Esc]);
            assert_eq!(intent(&mut app), FriendIntent::Cancel(id));
        } else {
            keys(&mut app, &[PageDown, Enter]);
            assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
            apply(
                &mut app,
                FriendUpdate::ContactResult(id, target, "Name checked".into(), vec![]),
            );
            assert!(frame(&mut app, 40, 12).contains("Name checked"));
        }
    }
    assert!(app.data.profile.refresh_relays.is_empty());
}

#[test]
fn background_checks_keep_the_request_contact_until_the_result_closes() {
    let mut app = TuiApp::demo();
    let row = approved(Some("Original"), None);
    let target = row.id();
    let mut dest = destinations(None);
    dest.mode = LookupMode::ProfileOnly;
    app.data.profile.sources = dest.configured.clone();
    for (index, summary) in [
        "Public profile checked",
        "Profile check failed",
        "Settings changed",
    ]
    .into_iter()
    .enumerate()
    {
        app.apply_command(UiCommand::ContactsReplaced(vec![row.clone()]));
        app.apply_command(UiCommand::ContactsReplaced(vec![row.clone(), contact(3)]));
        keys(&mut app, &[Char('d'), BackTab, Enter]);
        let FriendIntent::RefreshName(id, requested, _) = intent(&mut app) else {
            panic!()
        };
        assert_eq!(requested, target);
        apply(&mut app, FriendUpdate::Destinations(id, dest.clone()));
        keys(&mut app, &[PageDown, Enter, Char('f'), Down]);
        assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
        assert_eq!(app.active_id(), Some(contact(3).id()));
        app.apply_command(UiCommand::ContactsReplaced(vec![
            contact(3),
            approved(Some("Renamed"), None),
        ]));
        let update = if index == 2 {
            FriendUpdate::Failed(id, summary.into(), vec![])
        } else {
            FriendUpdate::ContactResult(id, target, summary.into(), vec![])
        };
        apply(&mut app, update.clone());
        keys(&mut app, &[Char('f')]);
        let result = frame(&mut app, 40, 12);
        assert!(
            result.contains(summary) && result.contains("Contact · \"Renamed\""),
            "{result}"
        );
        app.apply_command(UiCommand::ContactsReplaced(vec![contact(3)]));
        let result = frame(&mut app, 120, 26);
        assert!(
            result.contains("Contact #2 no longer active") && !result.contains("Contact 3"),
            "{result}"
        );
        keys(&mut app, &[Esc]);
        let next = prepare(&mut app, &other_account().npub());
        apply(&mut app, update);
        apply(
            &mut app,
            FriendUpdate::Failed(next, "Search unavailable".into(), vec![]),
        );
        let result = frame(&mut app, 40, 12);
        assert!(
            result.contains("Search unavailable") && !result.contains("Contact #2"),
            "{result}"
        );
        keys(&mut app, &[Esc]);
    }
}

#[test]
fn name_status_distinguishes_stale_and_confirmed_results_under_a_local_alias() {
    use crate::domain::friend::{RefreshResult, RefreshStatus};
    let mut app = TuiApp::demo();
    let mut row =
        approved(Some("Local"), None).with_profile(Some(Alias::new("Bob".into()).unwrap()), None);
    for (result, expected) in [
        (RefreshResult::Empty, "No profile found"),
        (RefreshResult::Failure, "Check failed"),
        (RefreshResult::Success, "Profile confirmed"),
    ] {
        row.refresh = Some(RefreshStatus {
            result,
            next: Some(nostr::types::Timestamp::from_secs(2_000_000_000)),
        });
        app.apply_command(UiCommand::ContactsReplaced(vec![row.clone()]));
        keys(&mut app, &[Char('d')]);
        let text = frame(&mut app, 120, 26);
        assert!(text.contains("#2 · Local") && text.contains("Public name · \"Bob\""));
        assert!(
            text.contains(expected) && text.contains("Next eligible · 2033-05-18 03:33:20 UTC")
        );
        assert_eq!(
            text.contains("cached name stale"),
            result != RefreshResult::Success
        );
        keys(&mut app, &[Esc]);
    }
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(2)]));
    keys(&mut app, &[Char('d')]);
    assert!(!frame(&mut app, 120, 26).contains("Check name once"));
}

#[test]
fn matching_names_keep_distinct_keys_across_reorder_and_rename() {
    use crate::domain::identity::AccountId;
    let other = other_account();
    let public = Alias::new("同名の友達との会話".into()).unwrap();
    let mut first = approved(None, None).with_profile(Some(public.clone()), None);
    first.approval_required = true;
    let row = crate::tui::tests::verified_contact(3);
    let second = ContactView::new(row.id(), Some(public), Some(other), row.devices, false);
    let mut app = TuiApp::demo();
    app.apply_command(UiCommand::ContactsReplaced(vec![
        first.clone(),
        second.clone(),
    ]));
    let list = frame(&mut app, 40, 12);
    for key in [account_id(), other] {
        let npub = key.npub();
        assert!(
            list.contains(&format!("·{}", &npub[AccountId::NPUB_LEN - 6..])),
            "{list}"
        );
    }
    let imitation = app.data.contacts[0].compact_label();
    let third_key = AccountId::from_public_key(
        nostr::key::PublicKey::from_hex(
            "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798",
        )
        .unwrap(),
    )
    .unwrap();
    let row = crate::tui::tests::verified_contact(4);
    let third = ContactView::new(row.id(), None, Some(third_key), row.devices, false)
        .with_profile(Some(Alias::new(imitation.clone()).unwrap()), None);
    app.apply_command(UiCommand::ContactsReplaced(vec![
        first.clone(),
        second.clone(),
        third,
    ]));
    let rendered = frame(&mut app, 40, 12);
    let third_suffix = &third_key.npub()[AccountId::NPUB_LEN - 6..];
    assert!(rendered.contains(&format!("·{third_suffix}")), "{rendered}");
    assert_ne!(app.data.contacts[2].compact_label(), imitation);
    keys(&mut app, &[Tab, Char('i'), Char('Z'), Esc]);
    app.apply_command(UiCommand::IncomingMessage {
        contact_id: first.id(),
        message_id: crate::protocol::MessageId::new([2; 16]),
        sent_at_unix_ms: 0,
        body: "same conversation".into(),
    });
    app.apply_command(UiCommand::ContactsReplaced(vec![
        second.clone(),
        first.clone(),
    ]));
    let chat = frame(&mut app, 40, 12);
    assert!(
        chat.contains("Approval needed") && chat.contains("·08laer"),
        "{chat}"
    );
    let renamed = first.with_profile(Some(Alias::new("Amy".into()).unwrap()), None);
    app.apply_command(UiCommand::ContactsReplaced(vec![second, renamed]));
    assert!(frame(&mut app, 40, 12).contains("Approval needed · Amy "));
    assert_eq!(app.chat_props().draft, "Z");
    assert_eq!(app.chat_props().messages[0].body, "same conversation");
}

#[test]
fn alias_and_address_status_do_not_change_unread_or_copy_target() {
    let name = "amy@example.org";
    let mut app = TuiApp::demo();
    let verified = Some(Address::Verified(name.into()));
    let public = Some(Alias::new("Bob".into()).unwrap());
    let row = approved(Some("Amy"), None).with_profile(public.clone(), verified.clone());
    let contact_id = row.id();
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(3), row]));
    assert_eq!(app.data.contacts[1].label(), "Amy");
    keys(&mut app, &[Down, Char('d')]);
    let text = frame(&mut app, 120, 24);
    assert!(text.contains("#2 · Amy"));
    assert!(text.contains("Public name · \"Bob\""));
    assert!(text.contains("NIP-05 · Verified · amy@example.org"));
    assert!(text.contains("Refresh name and devices"));
    keys(&mut app, &[Esc, Up]);
    app.data.contacts[1].unread_count = 3;
    for (row, expected) in [
        (
            approved(None, None).with_profile(public, verified.clone()),
            "Bob".to_owned(),
        ),
        (approved(None, verified.clone()), name.to_owned()),
        (
            approved(None, Some(Address::Unavailable(name.into()))),
            account_id().npub(),
        ),
    ] {
        app.apply_command(UiCommand::ContactsReplaced(vec![contact(3), row]));
        assert_eq!(app.data.contacts[1].label(), expected);
        assert_eq!(app.data.contacts[1].unread_count, 3);
    }
    keys(&mut app, &[Down, Char('d')]);
    let text = frame(&mut app, 120, 24);
    assert!(text.contains("Verification unavailable"));
    assert!(!text.contains(crate::tui::tests::ENDPOINT));
    keys(&mut app, &[Tab, Enter]);
    let FriendIntent::Copy(id, target, account) = intent(&mut app) else {
        panic!()
    };
    assert_eq!((target, account), (contact_id, account_id()));
    apply(
        &mut app,
        FriendUpdate::Failed(id, "Copy failed".into(), vec![]),
    );
    keys(&mut app, &[Esc, Char('d'), Tab, Tab, Enter]);
    let FriendIntent::Refresh(id, target) = intent(&mut app) else {
        panic!()
    };
    assert_eq!(target, contact_id);
    keys(&mut app, &[Esc]);
    assert_eq!(intent(&mut app), FriendIntent::Cancel(id));
    keys(&mut app, &[Char('d'), Tab, Tab, Tab, Enter]);
    let FriendIntent::Recheck(id, target) = intent(&mut app) else {
        panic!()
    };
    assert_eq!(target, contact_id);
    let mut dest = destinations(Some(name));
    dest.account = Some(account_id());
    apply(&mut app, FriendUpdate::Destinations(id, dest));
    keys(&mut app, &[PageDown, Enter]);
    assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
    keys(&mut app, &[Char('f'), Up]);
    assert_eq!(app.active_id(), Some(contact(3).id()));
    app.apply_command(UiCommand::ContactsReplaced(vec![
        contact(3),
        approved(Some("Amy"), None),
    ]));
    apply(
        &mut app,
        FriendUpdate::ContactResult(
            id,
            contact_id,
            "amy@example.org reassigned from contact #2".into(),
            vec!["Removal verified after write error.".into()],
        ),
    );
    keys(&mut app, &[Char('f')]);
    let warning = frame(&mut app, 40, 12).replace('│', "");
    assert!(warning.contains("amy@example.org reassigned from contact #2"));
    assert!(
        warning.contains("Contact · \"Amy\"") && warning.contains("verified after write error")
    );
    assert!(!warning.contains("Contact 3"));
    app.apply_command(UiCommand::ContactsReplaced(vec![
        contact(3),
        approved(Some("Renamed"), None),
    ]));
    assert!(frame(&mut app, 120, 26).contains("Contact · \"Renamed\""));
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(3)]));
    let warning = frame(&mut app, 40, 12).replace('│', "");
    assert!(warning.contains("amy@example.org reassigned from contact #2"));
    assert!(!warning.contains("Contact ·") && !warning.contains("Contact 3"));
}

#[test]
fn device_alias_is_local_clearable_and_removal_can_be_cancelled() {
    let mut app = TuiApp::demo();
    let row = contact(2);
    let id = row.id();
    assert_eq!(row.label(), "Contact 2");
    app.apply_command(UiCommand::ContactsReplaced(vec![row]));
    keys(&mut app, &[Char('d'), Enter]);
    app.update(Action::Paste("bad\x1b[2J".into()));
    let text = frame(&mut app, 40, 12);
    assert!(text.contains("Invalid") && !text.contains("bad"));
    keys(&mut app, &[Enter]);
    assert!(app.take_effect().is_none());
    keys(&mut app, &[Char('A'), Enter]);
    let FriendIntent::Rename(request, target, Some(alias)) = intent(&mut app) else {
        panic!()
    };
    assert_eq!(target, id);
    assert_eq!(alias.as_str(), "A");
    apply(
        &mut app,
        FriendUpdate::Finished(request, "Updated".into(), vec![]),
    );
    app.apply_command(UiCommand::ContactsReplaced(vec![approved(Some("A"), None)]));
    keys(&mut app, &[Esc, Char('d'), Enter, Backspace, Enter]);
    let FriendIntent::Rename(request, target, None) = intent(&mut app) else {
        panic!()
    };
    assert_eq!(target, id);
    apply(
        &mut app,
        FriendUpdate::Finished(request, "Cleared".into(), vec![]),
    );
    keys(&mut app, &[Esc, Char('x'), Down, Down, Down, Enter, Esc]);
    assert!(app.take_effect().is_none());
    assert_eq!(app.data.contacts[0].id(), id);
}
