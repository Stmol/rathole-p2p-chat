use super::*;

fn review(app: &mut TuiApp) -> (RefreshId, Vec<Relay>) {
    keys(app, &[Char('p'), Tab, Tab, Tab, Enter]);
    let text = frame(app, 120, 26);
    for source in &app.data.profile.sources {
        assert!(text.contains(&format!("[ ] {}", source.as_str())), "{text}");
    }
    keys(app, &[BackTab, Enter]);
    assert!(app.take_effect().is_none());
    assert!(frame(app, 40, 12).contains("Select a search relay first"));
    keys(app, &[BackTab, Enter, Tab, Enter]);
    let ProfileIntent::ReviewRefresh(id, selected) = intent(app) else {
        panic!()
    };
    assert_eq!(selected, [app.data.profile.sources[1].clone()]);
    (id, selected)
}

fn sources() -> Vec<Relay> {
    ["wss://first.example.org", "wss://second.example.org"]
        .map(|url| Relay::saved(url).unwrap())
        .into()
}

#[test]
fn daily_consent_requires_the_complete_disclosure_and_stop_is_independent() {
    for role in [ProfileRole::Primary, ProfileRole::Linked] {
        let mut app = TuiApp::demo();
        app.data.profile.role = role;
        app.data.profile.sources = sources();
        let (id, selected) = review(&mut app);
        apply(&mut app, RefreshReady(id, selected.clone()));
        let wide = frame(&mut app, 120, 26);
        for expected in [
            "your IP",
            "public keys of all current",
            "future active account friends",
            "immediately",
            "every 24 hours",
            "after 1 hour",
            "y Save daily checks",
            selected[0].as_str(),
        ] {
            assert!(wide.contains(expected), "{expected} in {wide}");
        }
        assert!(!wide.contains("first.example.org"));
        keys(&mut app, &[Char('y')]);
        assert!(app.take_effect().is_none());
        keys(&mut app, &[PageDown, Char('y')]);
        assert_eq!(
            intent(&mut app),
            ProfileIntent::ConfirmRefresh(id, selected.clone())
        );
        keys(&mut app, &[Esc]);
        assert!(app.overlay_open() && app.take_effect().is_none());
        let mut view = app.data.profile.clone();
        view.refresh_relays = selected.clone();
        apply(&mut app, Snapshot(view.clone()));
        apply(&mut app, RefreshSaved(id));
        let saved = frame(&mut app, 120, 26);
        assert!(saved.contains("Daily name checks · On") && saved.contains(selected[0].as_str()));
        keys(&mut app, &[Tab, Tab, Tab, Tab, Enter]);
        assert!(frame(&mut app, 40, 12).contains("Stop daily name checks"));
        assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
        keys(&mut app, &[Enter]);
        assert!(app.take_effect().is_none());
        keys(&mut app, &[PageDown, Char('y')]);
        let ProfileIntent::StopRefresh(stop) = intent(&mut app) else {
            panic!()
        };
        app.update(Action::Quit);
        assert!(!app.should_quit);
        view.refresh_relays.clear();
        apply(&mut app, Snapshot(view));
        apply(&mut app, RefreshStopped(stop));
        let stopped = frame(&mut app, 120, 26);
        assert!(
            stopped.contains("Daily name checks · Off")
                && !stopped.contains("Stop daily name checks")
        );
    }
}

#[test]
fn daily_stop_releases_the_foreground_on_cancel_or_policy_loss_and_refuses_a_full_queue() {
    let mut app = TuiApp::demo();
    app.data.profile.sources = sources();
    app.data.profile.refresh_relays = sources();
    let open = [Char('p'), Tab, Tab, Tab, Tab, Enter];
    keys(&mut app, &open);
    let (effects, mut sent) = tokio::sync::mpsc::channel(3);
    crate::tui::dispatch_effect(&mut app, &effects);
    keys(&mut app, &[Esc]);
    crate::tui::dispatch_effect(&mut app, &effects);
    keys(&mut app, &open);
    crate::tui::dispatch_effect(&mut app, &effects);
    assert!(frame(&mut app, 120, 26).contains("Review failed: busy"));
    keys(&mut app, &[PageDown, Char('y')]);
    assert!(app.take_effect().is_none());
    assert_eq!(
        sent.try_recv().unwrap(),
        UiEffect::Profile(ProfileIntent::HoldReview)
    );
    assert_eq!(
        sent.try_recv().unwrap(),
        UiEffect::Profile(ProfileIntent::Cancel)
    );
    assert!(sent.try_recv().is_err());
    keys(&mut app, &[Esc]);
    keys(&mut app, &open);
    assert_eq!(intent(&mut app), ProfileIntent::HoldReview);
    let mut disabled = app.data.profile.clone();
    disabled.refresh_relays.clear();
    apply(&mut app, Snapshot(disabled));
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    keys(&mut app, &[PageDown, Char('y')]);
    assert!(app.take_effect().is_none());
}

#[test]
fn cancelled_mismatched_and_blocked_daily_reviews_cannot_enable_checks() {
    let mut app = TuiApp::demo();
    app.data.profile.role = ProfileRole::Linked;
    keys(&mut app, &[Char('p')]);
    let unavailable = frame(&mut app, 100, 24);
    assert!(
        unavailable.contains("Enable Search") && !unavailable.contains("Choose daily name checks")
    );
    keys(&mut app, &[Esc]);
    app.data.profile.sources = sources();
    let (id, selected) = review(&mut app);
    apply(&mut app, RefreshReady(id, selected.clone()));
    keys(&mut app, &[Esc]);
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    let (new, _) = review(&mut app);
    apply(&mut app, RefreshReady(id, selected));
    let (commands, inbox) = std::sync::mpsc::channel();
    let (effects, mut sent) = tokio::sync::mpsc::channel(1);
    commands
        .send(UiCommand::Profile(RefreshReady(new, sources())))
        .unwrap();
    crate::tui::drain_commands(&mut app, &inbox, &effects);
    assert_eq!(
        sent.try_recv().unwrap(),
        UiEffect::Profile(ProfileIntent::Cancel)
    );
    assert!(frame(&mut app, 120, 26).contains("Destinations changed"));
    keys(&mut app, &[Esc]);
    let (id, selected) = review(&mut app);
    apply(&mut app, RefreshReady(id, selected));
    app.apply_command(UiCommand::SettingsBlocked("Policy unavailable".into()));
    assert_eq!(intent(&mut app), ProfileIntent::Cancel);
    keys(&mut app, &[Esc, PageDown, Char('y')]);
    let paused = frame(&mut app, 120, 26);
    assert!(paused.contains("Daily checks paused") && !paused.contains("Choose daily name checks"));
    assert!(app.take_effect().is_none());
}
