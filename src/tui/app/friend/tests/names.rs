//! Drive the rendered friend flow. Only the session can offer a candidate
//! or a roster. A local selection must never count as a key comparison.
use super::*;
use crate::domain::friend::{Candidate, NameQuery};

fn index() -> RelayHint {
    RelayHint::parse("wss://index.example.org/").unwrap()
}

fn indexes(app: &mut TuiApp) -> FriendId {
    let id = prepare(app, "Боб");
    app.data.profile.sources = destinations(None).configured;
    apply(
        app,
        FriendUpdate::Indexes(
            id,
            NameQuery::parse("Боб").unwrap(),
            vec![app.data.profile.sources[0].clone(), index().relay().clone()],
        ),
    );
    id
}

fn results(app: &mut TuiApp) -> FriendId {
    let id = indexes(app);
    keys(app, &[Char('2'), PageDown, Enter]);
    assert_eq!(
        intent(app),
        FriendIntent::SearchNames(id, vec![index().relay().clone()])
    );
    keys(app, &[Char('f')]);
    let rows = [other_account(), account_id()]
        .map(|account| Candidate {
            account,
            name: Alias::new("Боб".into()).unwrap(),
        })
        .into();
    apply(
        app,
        FriendUpdate::Candidates(
            id,
            rows,
            vec!["Partial coverage".into(), "Index unavailable".into()],
        ),
    );
    assert!(app.friend_needs_cancel() && !app.overlay_open());
    keys(app, &[Char('f')]);
    id
}

fn select(app: &mut TuiApp) -> (FriendId, Destinations) {
    let id = results(app);
    keys(app, &[Down, Enter, Char('v'), Char('y')]);
    assert_eq!(intent(app), FriendIntent::SelectCandidate(id, account_id()));
    let mut dest = destinations(None);
    dest.mode = LookupMode::Candidate;
    dest.hints.push(index());
    (id, dest)
}

#[test]
fn name_search_is_one_shot_and_cancellable_until_key_dispatch() {
    let mut app = TuiApp::demo();
    let id = indexes(&mut app);
    let wide = frame(&mut app, 120, 26);
    assert!(wide.contains("Боб") && wide.contains("text and your IP"));
    assert!(wide.contains("1 [ ] wss://source") && wide.contains("2 [ ] wss://index"));
    assert!(wide.contains("Search by public name"));
    assert!(wide.contains("source.example.org/ · Configured"));
    assert!(wide.contains("index.example.org/ · Optional index"));
    assert!(!format!("{app:?}").contains("Боб"));
    keys(
        &mut app,
        &[PageDown, Enter, Char('2'), Char('2'), PageDown, Enter],
    );
    assert!(app.take_effect().is_none());
    keys(&mut app, &[Esc]);
    assert_eq!(intent(&mut app), FriendIntent::Cancel(id));

    let next = results(&mut app);
    for (width, height) in [(40, 12), (120, 26)] {
        let text = frame(&mut app, width, height);
        assert_eq!(text.matches("Боб").count(), 2);
        for key in [other_account(), account_id()] {
            let npub = key.npub();
            assert!(
                text.contains(&format!("…{} · Боб", &npub[npub.len() - 6..])),
                "{text}"
            );
        }
        assert!(text.contains("Partial coverage") && text.contains("Index unavailable"));
        if width == 120 {
            assert!(text.contains("trusted Nostr ID"));
        }
    }
    keys(&mut app, &[Tab, Esc]);
    assert_eq!(intent(&mut app), FriendIntent::Cancel(next));
    apply(
        &mut app,
        FriendUpdate::Destinations(next, destinations(None)),
    );
    assert!(!app.overlay_open() && app.data.contacts.is_empty());
}

#[test]
fn name_outcomes_leave_direct_lookup_to_a_fresh_preview_and_consent() {
    let mut app = TuiApp::demo();
    for outcome in [
        "No indexes available",
        "name search unsupported",
        "unavailable",
        "No matching public names",
    ] {
        if outcome == "No indexes available" {
            let id = prepare(&mut app, "Amy");
            apply(&mut app, FriendUpdate::NoIndexes(id));
        } else {
            let id = indexes(&mut app);
            keys(&mut app, &[Char('2'), PageDown, Enter]);
            assert_eq!(
                intent(&mut app),
                FriendIntent::SearchNames(id, vec![index().relay().clone()])
            );
            let result = if outcome == "No matching public names" {
                FriendUpdate::Finished(id, outcome.into(), vec![])
            } else {
                FriendUpdate::Failed(
                    id,
                    "No confirmed matches".into(),
                    vec!["Partial coverage".into(), outcome.into()],
                )
            };
            apply(&mut app, result);
        }
        for (width, height) in [(120, 26), (40, 12)] {
            let text = frame(&mut app, width, height).replace('│', "");
            assert!(
                text.contains(outcome) && text.contains("trusted Nostr ID or NIP-05 address"),
                "{text}"
            );
            assert!(text.contains("Esc, then f") && !text.contains("Enter Search"));
        }
        keys(&mut app, &[Enter, Char('v'), Char('y'), Esc]);
        assert!(app.take_effect().is_none() && app.data.contacts.is_empty());
    }
    let id = prepare(&mut app, &account_id().npub());
    apply(&mut app, FriendUpdate::Destinations(id, destinations(None)));
    let view = frame(&mut app, 120, 26);
    assert!(view.contains("wss://source.example.org/") && !view.contains(index().relay().as_str()));
    assert!(app.take_effect().is_none());
    keys(&mut app, &[PageDown, Enter]);
    assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
    keys(&mut app, &[Esc]);
    assert_eq!(intent(&mut app), FriendIntent::Cancel(id));
}

#[test]
fn failed_selection_uses_reserved_slot_to_release_live_search() {
    let mut app = TuiApp::demo();
    let id = results(&mut app);
    let (effects, mut queued) = tokio::sync::mpsc::channel(2);
    effects
        .try_send(UiEffect::RetryContact(contact(3).devices[0].grant))
        .unwrap();
    keys(&mut app, &[Enter]);
    crate::tui::dispatch_effect(&mut app, &effects);
    assert!(matches!(queued.try_recv(), Ok(UiEffect::RetryContact(_))));
    assert_eq!(
        queued.try_recv().unwrap(),
        UiEffect::Friend(FriendIntent::Cancel(id))
    );
    assert!(frame(&mut app, 120, 26).contains("failed: busy, retry"));
    assert!(!app.friend_needs_cancel());
}

#[test]
fn candidate_rejects_a_different_key_or_trusted_route_and_requires_device_sources() {
    for change in ["account", "route", "no device sources"] {
        let mut app = TuiApp::demo();
        let (id, mut dest) = select(&mut app);
        match change {
            "account" => dest.account = Some(other_account()),
            "route" => dest.mode = LookupMode::Direct(PublicIdFormat::Npub),
            _ => {
                app.data.profile.sources.clear();
                dest.configured.clear();
            }
        }
        apply(&mut app, FriendUpdate::Destinations(id, dest));
        if change == "no device sources" {
            keys(&mut app, &[Char('1'), PageDown, PageDown, Enter]);
            assert!(frame(&mut app, 40, 12).contains("Enable Search"));
            assert!(app.take_effect().is_none());
            keys(&mut app, &[Esc]);
        }
        assert_eq!(intent(&mut app), FriendIntent::Cancel(id));
    }
}

#[test]
fn cancelling_after_key_comparison_preserves_the_original_chat_and_draft() {
    let mut app = TuiApp::demo();
    let original = contact(3);
    app.apply_command(UiCommand::ContactsReplaced(vec![original.clone()]));
    keys(&mut app, &[Tab, Char('i'), Char('A'), Esc]);
    let (id, dest) = select(&mut app);
    apply(&mut app, FriendUpdate::Destinations(id, dest));
    keys(&mut app, &[PageDown, PageDown, Enter]);
    assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
    apply(
        &mut app,
        FriendUpdate::Review(id, preview(ApprovalAction::Add, None), vec![]),
    );
    keys(&mut app, &[PageDown, PageDown, Char('v'), Esc]);
    assert_eq!(intent(&mut app), FriendIntent::Cancel(id));
    assert_eq!(app.focus, crate::tui::action::Panel::Chat);
    assert_eq!(app.chat_props().draft, "A");
    assert_eq!(app.data.contacts, [original]);
}

#[test]
fn only_the_current_fully_reviewed_account_can_be_compared_and_approved() {
    let mut app = TuiApp::demo();
    let original = contact(3);
    app.apply_command(UiCommand::ContactsReplaced(vec![original.clone()]));
    let (id, dest) = select(&mut app);
    apply(&mut app, FriendUpdate::Destinations(id, dest));
    let wide = frame(&mut app, 120, 26);
    assert!(wide.contains(&account_id().npub()) && wide.contains("Profile and devices"));
    assert!(wide.contains("profile only") && wide.contains("1 [ ] wss://index"));
    keys(&mut app, &[Char('1'), Enter]);
    assert!(app.take_effect().is_none());
    keys(&mut app, &[PageDown, PageDown, Enter]);
    assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![index()]));
    let mut current = preview(ApprovalAction::Add, None);
    current.public_name = Some(Alias::new("Robert".into()).unwrap());
    apply(
        &mut app,
        FriendUpdate::Review(id, current, vec!["Name changed".into()]),
    );
    let wide = frame(&mut app, 120, 26);
    assert!(wide.contains("Name changed") && wide.contains("Robert") && !wide.contains("Боб"));
    assert!(wide.contains(&account_id().npub()) && wide.contains("v I compared"));
    assert!(
        wide.contains("Optional private alias later.")
            && wide.contains("Select the new friend in Contacts, then d → Edit alias"),
        "{wide}"
    );
    let top = frame(&mut app, 40, 12).replace(['│', ' '], "");
    assert!(top.contains(&account_id().npub()));
    keys(&mut app, &[Char('v'), PageDown, PageDown, Char('y')]);
    assert!(app.take_effect().is_none());
    let bottom = frame(&mut app, 40, 12).replace('│', "");
    assert!(bottom.contains("d → Edit alias") && bottom.contains("v I compared"));
    keys(&mut app, &[Char('v')]);
    let resized = frame(&mut app, 45, 13);
    assert!(resized.contains("PgDn Read more") && !resized.contains("y Add friend"));
    app.update(Action::ConfirmReview);
    assert!(app.take_effect().is_none());
    keys(&mut app, &[PageDown, PageDown, Char('y')]);
    assert_eq!(
        intent(&mut app),
        FriendIntent::Confirm(
            id,
            ApprovalAction::Add,
            KeyConfirmation::Compared(account_id())
        )
    );
    let row = |alias| {
        approved(alias, None).with_profile(Some(Alias::new("Robert".into()).unwrap()), None)
    };
    let added = row(None);
    let target = added.id();
    app.apply_command(UiCommand::ContactsReplaced(vec![original.clone(), added]));
    apply(
        &mut app,
        FriendUpdate::Finished(id, "Friend added".into(), vec![]),
    );
    assert_eq!(app.data.contacts[1].label(), "Robert");
    assert_eq!(app.active_id(), Some(original.id()));
    keys(&mut app, &[Esc, Down, Char('d'), Enter, Char('R'), Enter]);
    let FriendIntent::Rename(rename, contact, Some(alias)) = intent(&mut app) else {
        panic!("expected local edit")
    };
    assert_eq!(contact, target);
    assert_eq!(alias.as_str(), "R");
    app.apply_command(UiCommand::ContactsReplaced(vec![
        original.clone(),
        row(Some("R")),
    ]));
    apply(
        &mut app,
        FriendUpdate::Finished(rename, "Local alias updated".into(), vec![]),
    );
    assert_eq!(app.data.contacts[1].label(), "R");
    keys(&mut app, &[Esc, Char('d'), Enter, Backspace, Enter]);
    let FriendIntent::Rename(clear, contact, None) = intent(&mut app) else {
        panic!("expected local alias removal")
    };
    assert_eq!(contact, target);
    app.apply_command(UiCommand::ContactsReplaced(vec![
        original.clone(),
        row(None),
    ]));
    apply(
        &mut app,
        FriendUpdate::Finished(clear, "Local alias updated".into(), vec![]),
    );
    assert_eq!(app.data.contacts[0], original);
    assert_eq!(app.data.contacts[1].label(), "Robert");
}

#[test]
fn expired_comparison_and_missing_roster_never_offer_access() {
    let mut app = TuiApp::demo();
    let (id, dest) = select(&mut app);
    apply(&mut app, FriendUpdate::Destinations(id, dest));
    keys(&mut app, &[PageDown, PageDown, Enter]);
    assert_eq!(intent(&mut app), FriendIntent::Search(id, vec![]));
    apply(
        &mut app,
        FriendUpdate::Review(id, preview(ApprovalAction::Add, None), vec![]),
    );
    keys(&mut app, &[PageDown, PageDown, Char('v')]);
    assert!(frame(&mut app, 40, 12).contains("y Add friend"));
    apply(
        &mut app,
        FriendUpdate::Failed(id, "Review expired".into(), vec![]),
    );
    keys(&mut app, &[Char('y'), Esc]);
    assert!(app.take_effect().is_none());
    for reason in ["No confirmed device record", "Rathole device list expired"] {
        let (next, dest) = select(&mut app);
        apply(&mut app, FriendUpdate::Destinations(next, dest));
        keys(&mut app, &[PageDown, PageDown, Enter]);
        assert_eq!(intent(&mut app), FriendIntent::Search(next, vec![]));
        apply(
            &mut app,
            FriendUpdate::Review(id, preview(ApprovalAction::Add, None), vec![]),
        );
        apply(
            &mut app,
            FriendUpdate::DeviceListUnavailable(next, reason.into(), vec![]),
        );
        let view = frame(&mut app, 40, 12).replace('│', "");
        assert!(view.contains(reason) && view.contains("public profile alone"));
        assert!(view.contains("Publish profile → Device list") && view.contains("Enable Search"));
        keys(&mut app, &[Char('v'), Char('y'), Esc]);
        assert!(app.take_effect().is_none() && app.data.contacts.is_empty());
    }
}
