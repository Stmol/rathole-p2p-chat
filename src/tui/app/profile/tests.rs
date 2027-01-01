//! Exercise the real render/input boundary, including the frame that authorises
//! a confirmation after scrolling. No network or platform clipboard is needed.
use super::*;
use crate::tui::app::form_tests::{frame, keys};
use crate::{
    domain::{
        account_profile::{
            DevicePreview, Kind, MetadataPreview, ProfileUpdate::*, PublicationChoice,
            PublicationPreview, PublicationTargets,
        },
        nostr::{Relay, RelayHint},
        profile::PublicProfile,
    },
    tui::{
        UiCommand,
        input::action_for_event,
        tests::{account_id, contact},
        ui::{self, RenderedFrame},
    },
};
use crossterm::event::{Event, KeyCode::*, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};

mod refresh;

fn apply(app: &mut TuiApp, update: ProfileUpdate) {
    app.apply_command(UiCommand::Profile(update));
}
fn intent(app: &mut TuiApp) -> ProfileIntent {
    let Some(UiEffect::Profile(intent)) = app.take_effect() else {
        panic!("expected profile effect")
    };
    intent
}

fn preview(choice: PublicationChoice) -> PublicationPreview {
    PublicationPreview {
        npub: account_id().npub(),
        devices: choice.devices.as_ref().map(|_| DevicePreview {
            active: 2,
            withdrawn: 1,
            revision: 7,
            expires_at: 2_000_000_000,
        }),
        metadata: choice.name.as_ref().map(|(name, _)| MetadataPreview {
            name: Some("existing".into()),
            display_name: name.as_str().into(),
            previous_display_name: Some("Original".into()),
            incomplete: vec![Relay::saved("wss://read.example.org").unwrap()],
            preserved: "about, nip05, 2 tags".into(),
        }),
        choice,
    }
}

#[test]
fn setup_skip_or_save_offline_and_do_not_echo_secret_paste() {
    let mut app = TuiApp::demo();
    app.offer_setup(false);
    assert!(frame(&mut app, 40, 12).contains("Publication · Off"));
    keys(&mut app, &[Esc]);
    assert!(!app.overlay_open());
    assert_eq!(app.take_effect(), None);
    app.offer_setup(true);
    for text in [
        "bad\u{1b}[3m",
        "private:NSEC1example",
        "🙂ncryptsec1example",
    ] {
        app.update(action_for_event(
            Some(app.input_context()),
            Event::Paste(text.into()),
        ));
        let rendered = frame(&mut app, 40, 12);
        assert!(rendered.contains("Invalid or unsafe name"));
        assert!(!rendered.contains("example"));
        keys(&mut app, &[Esc]);
        app.offer_setup(false);
    }
    app.update(Action::Paste("Алиса".into()));
    keys(&mut app, &[Enter]);
    let ProfileIntent::Save(id, name) = intent(&mut app) else {
        panic!("local save only")
    };
    assert_eq!(name.as_str(), "Алиса");
    apply(&mut app, Failed(id, "Save failed"));
    assert!(frame(&mut app, 40, 12).contains("Save failed"));
    keys(&mut app, &[Enter]);
    let ProfileIntent::Save(retry, _) = intent(&mut app) else {
        panic!()
    };
    apply(&mut app, Saved(id));
    assert!(app.overlay_open());
    let mut view = app.data.profile.clone();
    view.name = Some(name);
    apply(&mut app, Snapshot(view));
    apply(&mut app, Saved(retry));
    assert!(!app.overlay_open());
    assert!(app.take_effect().is_none());
    app.offer_setup(false);
    assert!(!app.overlay_open());
}

#[test]
fn secret_prefix_blocks_remaining_input_and_save_until_editor_is_reopened() {
    for typed in [true, false] {
        let mut app = TuiApp::demo();
        app.offer_setup(false);
        if typed {
            for ch in "nsec1trailing".chars() {
                keys(&mut app, &[Char(ch)]);
            }
        } else {
            for part in ["nsec1", "trailing"] {
                app.update(action_for_event(
                    Some(app.input_context()),
                    Event::Paste(part.into()),
                ));
            }
        }
        keys(&mut app, &[Tab, Backspace, Enter]);
        let text = frame(&mut app, 40, 12);
        assert!(text.contains("Name entry blocked"));
        assert!(!text.contains("trailing") && !text.contains("nsec"));
        assert!(app.take_effect().is_none());
        keys(&mut app, &[Esc, Char('p'), Enter, Char('A'), Enter]);
        assert!(matches!(intent(&mut app),ProfileIntent::Save(_,name) if name.as_str()=="A"));
    }
}

#[test]
fn linked_profile_keeps_chat_focus_and_draft_without_owner_controls() {
    let mut app = TuiApp::demo();
    app.data.profile.role = ProfileRole::Linked;
    app.apply_command(UiCommand::ContactsReplaced(vec![contact(2)]));
    app.update(Action::FocusNext);
    app.update(Action::EnterInsert);
    app.update(Action::Paste("draft".into()));
    keys(&mut app, &[Esc, Char('p')]);
    let text = frame(&mut app, 120, 24);
    assert!(
        text.contains("Linked device") && text.contains("Only the primary controls publication")
    );
    assert!(!text.contains("Publish") && !text.contains(crate::tui::tests::ENDPOINT));
    keys(&mut app, &[BackTab, Enter, Enter]);
    let ProfileIntent::Copy(id) = intent(&mut app) else {
        panic!("bare ID")
    };
    apply(&mut app, Failed(id, "Clipboard failed"));
    let text = frame(&mut app, 120, 24);
    assert!(text.contains("Clipboard failed") && !text.contains("copied"));
    keys(&mut app, &[Esc]);
    assert_eq!(app.focus, crate::tui::action::Panel::Chat);
    assert_eq!(app.chat_props().draft, "draft");
}

#[test]
fn background_revocation_dismisses_only_the_matching_ready_review() {
    let id = RequestId(7);
    let hint = RelayHint::parse("wss://public.example.org/").unwrap();
    let share = PublicProfile::selected(account_id(), &[hint]).unwrap();
    let publication = preview(PublicationChoice {
        name: None,
        devices: Some(PublicationTargets {
            relays: vec![Relay::saved("wss://relay.example.org").unwrap()],
            retry: Retry::Once,
        }),
    });
    for (page, confirm) in [
        (Page::ShareReview(ShareId(id), share), "y Copy nprofile"),
        (Page::PublishReview(PublishId(id), publication), "y Publish"),
    ] {
        let mut app = TuiApp::demo();
        app.overlay.profile = Some(ProfileState::new(page));
        apply(&mut app, Failed(RequestId(6), "Obsolete failure"));
        assert!(frame(&mut app, 80, 24).contains(confirm));
        apply(&mut app, Failed(id, "Review invalidated"));
        app.apply_command(UiCommand::SettingsBlocked("External change".into()));
        keys(&mut app, &[Esc]);
        let text = frame(&mut app, 80, 24);
        assert!(
            text.contains("Review invalidated") && !text.contains(confirm),
            "{text}"
        );
        keys(&mut app, &[PageDown, Char('y')]);
        assert!(app.take_effect().is_none());
    }
}

#[test]
fn optional_share_is_single_use_and_reopens_without_hints() {
    let mut app = TuiApp::demo();
    let hints = vec![RelayHint::parse("wss://public.example.org/").unwrap()];
    app.data.profile.hints = hints.clone();
    let open = [Char('p'), Tab, Tab, Enter];
    keys(&mut app, &open);
    let select = [Down, Enter, Down, Enter];
    keys(&mut app, &select);
    let ProfileIntent::ReviewShare(first, _) = intent(&mut app) else {
        panic!()
    };
    keys(&mut app, &[Esc]);
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    keys(&mut app, &open);
    assert!(frame(&mut app, 40, 12).contains("[ ] wss://public.example.org/"));
    keys(&mut app, &select);
    let ProfileIntent::ReviewShare(second, _) = intent(&mut app) else {
        panic!()
    };
    assert_ne!(first, second);
    let preview = PublicProfile::selected(account_id(), &hints).unwrap();
    apply(&mut app, ShareReady(first, preview.clone()));
    keys(&mut app, &[Char('y')]);
    assert!(app.take_effect().is_none());
    apply(&mut app, ShareReady(second, preview));
    keys(&mut app, &[Enter]);
    assert!(app.take_effect().is_none());
    keys(&mut app, &[Char('y')]);
    assert_eq!(intent(&mut app), ProfileIntent::ConfirmShare(second, hints));
    keys(&mut app, &[Char('y')]);
    assert!(app.take_effect().is_none());
    apply(&mut app, Shared(second));
    assert!(frame(&mut app, 80, 24).contains("Profile copied"));
}

#[test]
fn setup_opt_in_requires_separate_review_and_reflow_restarts_disclosure() {
    let mut app = TuiApp::demo();
    let targets = vec![Relay::saved("wss://relay.example.org").unwrap()];
    app.data.profile.targets = targets.clone();
    app.offer_setup(false);
    keys(&mut app, &[Char('A'), Tab, Enter]);
    let ProfileIntent::Save(id, _) = intent(&mut app) else {
        panic!()
    };
    apply(&mut app, Saved(id));
    assert_eq!(app.take_effect(), None);
    let text = frame(&mut app, 40, 12);
    assert!(
        text.contains("[ ] Public name") && text.contains("[ ] Device list"),
        "{text}"
    );
    keys(&mut app, &[Tab, Enter, Tab, Enter, Tab, Tab, Enter]);
    let ProfileIntent::ReviewPublication(id, choice, sources) = intent(&mut app) else {
        panic!()
    };
    assert!(sources.is_empty());
    assert!(choice.name.is_none());
    assert_eq!(
        choice.devices,
        Some(PublicationTargets {
            relays: targets,
            retry: Retry::Once
        })
    );
    apply(&mut app, PublicationReady(id, preview(choice.clone())));
    keys(&mut app, &[Char('y')]);
    assert_eq!(app.take_effect(), None);
    keys(&mut app, &[PageDown]);
    assert!(frame(&mut app, 40, 12).contains("y Publish"));
    assert!(!frame(&mut app, 41, 12).contains("y Publish"));
    app.update(Action::ConfirmReview);
    assert_eq!(app.take_effect(), None);
    keys(&mut app, &[PageDown]);
    for modifier in [
        KeyModifiers::CONTROL,
        KeyModifiers::ALT,
        KeyModifiers::SHIFT,
    ] {
        assert!(frame(&mut app, 40, 12).contains("y Publish"));
        app.update(action_for_event(
            Some(app.input_context()),
            Event::Key(KeyEvent::new(Char('y'), modifier)),
        ));
        assert!(app.take_effect().is_none());
    }
    keys(&mut app, &[Char('y')]);
    assert_eq!(
        intent(&mut app),
        ProfileIntent::ConfirmPublication(id, choice)
    );
}

#[test]
fn owner_checks_only_name_sources_and_approves_both_events_in_one_review() {
    let mut app = TuiApp::demo();
    let read = Relay::saved("wss://read.example.org").unwrap();
    let write = Relay::saved("wss://name.example.org").unwrap();
    let devices = Relay::saved("wss://devices.example.org").unwrap();
    app.data.profile.sources = vec![read.clone()];
    app.data.profile.targets = vec![write.clone(), devices.clone()];
    app.data.profile.name = Some(Alias::new("Bob".into()).unwrap());

    keys(&mut app, &[Char('p'), BackTab, Enter, BackTab, Enter]);
    assert!(frame(&mut app, 40, 12).contains("Select a public name or device list"));
    keys(&mut app, &[Tab, Enter, Tab, Enter, Tab, Char('!')]);
    assert!(frame(&mut app, 40, 12).contains("Public draft · Bob!"));
    keys(
        &mut app,
        &[
            Enter, Enter, Tab, Tab, Enter, Tab, Tab, Enter, Tab, Tab, Enter,
        ],
    );
    let text = frame(&mut app, 80, 24);
    assert!(text.contains(read.as_str()) && text.contains(write.as_str()));
    assert!(!text.contains(devices.as_str()) && text.contains("y Check profile"));
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    keys(&mut app, &[Enter]);
    assert_eq!(app.take_effect(), None);
    keys(&mut app, &[PageDown, Char('y')]);
    let ProfileIntent::ReviewPublication(id, choice, sources) = intent(&mut app) else {
        panic!()
    };
    assert_eq!(sources, [read.clone(), write.clone()]);
    assert_eq!(
        choice.name,
        Some((
            Alias::new("Bob!".into()).unwrap(),
            PublicationTargets {
                relays: vec![write.clone()],
                retry: Retry::RetryTransient,
            }
        ))
    );
    assert_eq!(
        choice.devices,
        Some(PublicationTargets {
            relays: vec![devices.clone()],
            retry: Retry::Once,
        })
    );
    assert_eq!(app.data.profile.name.as_ref().unwrap().as_str(), "Bob");
    apply(&mut app, PublicationReady(id, preview(choice.clone())));
    let text = frame(&mut app, 90, 40);
    for expected in [
        "Previous display_name · \"Original\"",
        "display_name · \"Bob!\"",
        "name · \"existing\"",
        "about, nip05, 2 tags",
        "Incomplete checks",
        read.as_str(),
        write.as_str(),
        "two transient retries",
        "Active 2 · Withdrawn 1",
        devices.as_str(),
        "No retries",
    ] {
        assert!(text.contains(expected), "{expected} missing from {text}");
    }
    keys(&mut app, &[Char('y'), PageDown, Char('y')]);
    assert_eq!(app.take_effect(), None);
    keys(&mut app, &[PageDown, PageDown, PageDown, Enter]);
    assert_eq!(app.take_effect(), None);
    keys(&mut app, &[Char('y'), Char('y')]);
    assert_eq!(
        intent(&mut app),
        ProfileIntent::ConfirmPublication(id, choice)
    );
}

#[test]
fn public_draft_rejects_key_material_and_discarded_checks_cannot_resume() {
    let mut app = TuiApp::demo();
    app.data.profile.targets = vec![Relay::saved("wss://name.example.org").unwrap()];
    let edit = [Char('p'), BackTab, Enter, Enter, Tab, Tab];
    for input in ["embedded:NSEC1example", crate::tui::tests::ENDPOINT] {
        keys(&mut app, &edit);
        app.update(Action::Paste(input.into()));
        let text = frame(&mut app, 40, 12);
        assert!(text.contains("Name entry blocked") && !text.contains(input));
        keys(&mut app, &[Tab, Enter, Char('y'), Esc]);
        assert_eq!(app.take_effect(), None);
    }
    keys(&mut app, &edit);
    let choose = [Char('Ю'), Enter, Enter, Tab, Tab, Enter];
    keys(&mut app, &choose);
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    keys(&mut app, &[Esc]);
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    keys(&mut app, &edit);
    keys(&mut app, &choose);
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    keys(&mut app, &[PageDown, Char('y')]);
    let ProfileIntent::ReviewPublication(id, choice, _) = intent(&mut app) else {
        panic!()
    };
    assert!(choice.devices.is_none());
    keys(&mut app, &[Esc]);
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    apply(&mut app, PublicationReady(id, preview(choice)));
    assert!(!app.overlay_open());
    assert!(app.data.profile.name.is_none());
}

#[test]
fn partial_preview_cannot_approve_a_subset_or_a_stale_request() {
    let mut app = TuiApp::demo();
    app.data.profile.targets = vec![Relay::saved("wss://a.example.org").unwrap()];
    keys(
        &mut app,
        &[
            Char('p'),
            BackTab,
            Enter,
            Enter,
            Tab,
            Enter,
            Tab,
            Char('A'),
            Enter,
            Enter,
            Tab,
            Tab,
            Enter,
            Tab,
            Tab,
            Enter,
        ],
    );
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    keys(&mut app, &[PageDown, Char('y')]);
    let ProfileIntent::ReviewPublication(id, choice, _) = intent(&mut app) else {
        panic!()
    };
    assert!(choice.name.is_some() && choice.devices.is_some());
    let mut incomplete = preview(choice);
    incomplete.metadata = None;
    apply(&mut app, PublicationReady(id, incomplete));
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    assert!(frame(&mut app, 40, 12).contains("Publication changed"));
    keys(&mut app, &[PageDown, Char('y')]);
    assert_eq!(app.take_effect(), None);
}

#[test]
fn no_targets_and_resize_prompt_cannot_prepare_or_confirm() {
    let mut app = TuiApp::demo();
    keys(&mut app, &[Char('p'), BackTab, Enter, Enter]);
    assert!(frame(&mut app, 40, 12).contains("No eligible publication relays"));
    assert!(app.take_effect().is_none());
    let mut terminal = Terminal::new(TestBackend::new(39, 12)).unwrap();
    let mut result = RenderedFrame::Resize;
    terminal
        .draw(|frame| result = ui::render(frame, &app))
        .unwrap();
    let input = result.input_context(&mut app);
    assert!(input.is_none());
    assert_eq!(
        action_for_event(
            input,
            Event::Key(KeyEvent::new(Char('y'), KeyModifiers::NONE))
        ),
        Action::Noop
    );
}

#[test]
fn name_status_and_stop_are_independent_of_the_device_list_on_the_same_relay() {
    use crate::domain::account_profile::{
        Coverage, MetadataStatus, Outcome, RelayStatus, Renewal, Status,
    };
    let mut app = TuiApp::demo();
    let relay = Relay::saved("wss://both.example.org").unwrap();
    let accepted = RelayStatus {
        relay: relay.clone(),
        enabled: true,
        attempts: 1,
        outcome: Outcome::Accepted,
        due: None,
    };
    app.data.profile.name = Some(Alias::new("Private".into()).unwrap());
    app.data.profile.metadata = Some(MetadataStatus {
        display_name: Some("Approved".into()),
        event_id: "name-event".into(),
        coverage: Coverage::Complete,
        targets: vec![accepted.clone()],
    });
    app.data.profile.publication = Some(Status {
        event_id: "device-event".into(),
        renewal: Renewal::Due,
        coverage: Coverage::Unconfirmed,
        expires_at: 2_000_000_000,
        targets: vec![RelayStatus {
            outcome: Outcome::Failed,
            ..accepted
        }],
    });
    keys(&mut app, &[Char('p')]);
    let text = frame(&mut app, 90, 30);
    for expected in [
        "Private",
        "Approved",
        "Public name · Complete",
        "Device list · Unconfirmed",
        "Accepted",
        "Failed",
        "Renewal due",
    ] {
        assert!(text.contains(expected), "{expected} missing from {text}");
    }
    assert_eq!(text.matches(relay.as_str()).count(), 2);
    assert_eq!(text.matches("Expires").count(), 1);
    keys(&mut app, &[BackTab, BackTab, Enter]);
    assert!(frame(&mut app, 40, 12).contains("Public name · Stop"));
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    keys(&mut app, &[Char('y')]);
    let ProfileIntent::Stop(id, Kind::Metadata) = intent(&mut app) else {
        panic!()
    };
    let mut updated = app.data.profile.clone();
    updated.metadata = None;
    apply(&mut app, Snapshot(updated));
    apply(&mut app, Stopped(id));
    let text = frame(&mut app, 90, 30);
    assert!(text.contains("Public name · Off") && text.contains("Stop publication · Device list"));
    assert!(!text.contains("Stop publication · Public name"));
}

#[test]
fn paused_publication_replaces_retry_schedule_and_keeps_stop_after_reopening() {
    use crate::domain::account_profile::{Coverage, Outcome, RelayStatus, Renewal, Status};
    let mut app = TuiApp::demo();
    let relay = Relay::saved("wss://public.example.org").unwrap();
    app.data.profile.targets = vec![relay.clone()];
    app.data.profile.publication = Some(Status {
        event_id: "existing".into(),
        renewal: Renewal::Current,
        coverage: Coverage::Unconfirmed,
        expires_at: 2_000_000_000,
        targets: vec![RelayStatus {
            relay,
            enabled: true,
            attempts: 1,
            outcome: Outcome::Interrupted,
            due: Some(nostr::types::Timestamp::from_secs(1_999_999_000)),
        }],
    });
    keys(&mut app, &[Char('p')]);
    assert!(frame(&mut app, 90, 28).contains("Next retry"));
    keys(&mut app, &[BackTab, BackTab, Enter]);
    let mut paused = app.data.profile.clone();
    paused.publication_pause = Some("Paused until restart.");
    apply(&mut app, Snapshot(paused));
    assert!(frame(&mut app, 90, 28).contains("Paused until restart."));
    keys(&mut app, &[Esc, Char('p')]);
    let text = frame(&mut app, 90, 28);
    assert!(text.contains("Paused until restart.") && text.contains("Interrupted"));
    assert!(!text.contains("Next retry") && !text.contains("Refresh publication"));
    app.apply_command(UiCommand::SettingsBlocked("External change".into()));
    assert!(frame(&mut app, 90, 28).contains("External change"));
    keys(&mut app, &[Esc, Esc, Char('p')]);
    let text = frame(&mut app, 90, 28);
    assert!(text.contains("Settings blocked. Publication paused until restart."));
    assert!(!text.contains("Next retry") && !text.contains("Refresh publication"));
    assert!(text.contains("Stop publication"));
    keys(&mut app, &[BackTab, Enter]);
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    keys(&mut app, &[Char('y')]);
    assert!(matches!(
        intent(&mut app),
        ProfileIntent::Stop(_, Kind::Roster)
    ));
}

#[test]
fn refresh_requires_current_targets_and_stop_requires_explicit_confirmation() {
    use crate::domain::account_profile::{Coverage, Renewal, Status};
    let mut app = TuiApp::demo();
    let relay = Relay::saved("wss://public.example.org").unwrap();
    app.data.profile.targets = vec![relay.clone()];
    app.data.profile.publication = Some(Status {
        event_id: "existing".into(),
        renewal: Renewal::Due,
        coverage: Coverage::Unconfirmed,
        expires_at: 2_000_000_000,
        targets: vec![],
    });
    keys(
        &mut app,
        &[
            Char('p'),
            BackTab,
            BackTab,
            Enter,
            Tab,
            Enter,
            Tab,
            Enter,
            Tab,
            Enter,
            Tab,
            Enter,
        ],
    );
    let ProfileIntent::ReviewPublication(id, choice, _) = intent(&mut app) else {
        panic!()
    };
    assert_eq!(
        choice.devices,
        Some(PublicationTargets {
            relays: vec![relay],
            retry: Retry::RetryTransient
        })
    );
    let mut changed = app.data.profile.clone();
    changed.targets.clear();
    apply(&mut app, Snapshot(changed));
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    apply(&mut app, PublicationReady(id, preview(choice)));
    assert!(!frame(&mut app, 80, 24).contains("Review publication"));
    keys(&mut app, &[Char('y'), BackTab, Enter, Enter]);
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    assert!(frame(&mut app, 40, 12).contains("Remote copies can remain"));
    keys(&mut app, &[Char('y')]);
    let ProfileIntent::Stop(id, Kind::Roster) = intent(&mut app) else {
        panic!("stop expected")
    };
    let interrupt = Event::Key(KeyEvent::new(Char('c'), KeyModifiers::CONTROL));
    app.update(action_for_event(
        Some(app.input_context()),
        interrupt.clone(),
    ));
    assert!(!app.should_quit);
    // The resize prompt also accepts quit without an interactive frame.
    app.update(action_for_event(None, interrupt.clone()));
    assert!(!app.should_quit);
    keys(&mut app, &[Esc]);
    assert!(app.take_effect().is_none());
    let text = frame(&mut app, 40, 12);
    assert!(text.contains("Stopping publication") && !text.contains("Esc Leave"));
    apply(&mut app, Failed(id, "Could not verify stop."));
    assert!(!app.should_quit);
    assert!(frame(&mut app, 40, 12).contains("Could not verify stop."));
    keys(&mut app, &[Esc]);
    assert!(!app.overlay_open());
    app.update(action_for_event(Some(app.input_context()), interrupt));
    assert!(app.should_quit);
}
