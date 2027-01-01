//! The session owns at most one profile-only socket group. Foreground work
//! drops the daily future and its wake. After each control event the loop
//! re-arms a due check only if no review or foreground operation is pending.
//! A detached event must match the live generation, even after regrant.
use super::{ContactRepository, SessionRuntime, UiCommand};
use crate::{
    application::discovery::refresh::{Completion, Request, Scope},
    domain::{
        contact::ContactKind,
        friend::{FriendId, FriendUpdate, RefreshResult},
    },
    network::discovery::SourceStatus,
};
use anyhow::Result;
use nostr::types::Timestamp;
use std::{future::pending, pin::Pin, time::Duration};
use tokio::time::{Instant, sleep_until};

type Read = Pin<Box<dyn Future<Output = Completion> + Send + Sync>>;

pub(super) enum Event {
    Wake,
    Completed(u64, Box<Completion>),
}

struct Running {
    manual: Option<FriendId>,
    read: Read,
}

pub(super) struct RefreshSession {
    wake: Option<Instant>,
    running: Option<Running>,
    generation: u64,
    pub(super) paused: Option<&'static str>,
}

impl RefreshSession {
    pub(super) fn new(resume: bool) -> Self {
        Self {
            wake: resume.then(Instant::now),
            running: None,
            generation: 0,
            paused: None,
        }
    }

    pub(super) fn cancel(&mut self) {
        self.running = None;
        self.wake = None;
    }

    pub(super) fn pause(&mut self, reason: &'static str) {
        self.yield_to_foreground();
        self.paused = Some(reason);
    }

    pub(super) fn yield_to_foreground(&mut self) {
        if self.running.as_ref().is_none_or(|r| r.manual.is_none()) {
            self.cancel();
        }
    }

    pub(super) async fn next(&mut self) -> Event {
        if let Some(running) = &mut self.running {
            return Event::Completed(self.generation, Box::new(running.read.as_mut().await));
        }
        if let Some(at) = self.wake {
            sleep_until(at).await;
            return Event::Wake;
        }
        pending().await
    }
}

impl<R: ContactRepository> SessionRuntime<R> {
    pub(super) fn start_name_check(
        &mut self,
        request: Request,
        manual: Option<FriendId>,
    ) -> Result<()> {
        let read = request.dispatch(
            self.repository.book().current()?,
            self.settings.settings().nostr(),
        )?;
        self.refresh.generation = self
            .refresh
            .generation
            .checked_add(1)
            .expect("refresh generation exhausted");
        self.refresh.wake = None;
        self.refresh.running = Some(Running {
            manual,
            read: Box::pin(read),
        });
        Ok(())
    }

    fn daily_available(&self) -> Result<bool> {
        Ok(self.refresh.paused.is_none()
            && self.blocked.is_none()
            && !self.friend.busy()
            && !self.profile.reviewing()
            && self.repository.has_daily_checks()?)
    }

    pub(super) fn schedule_refresh(&mut self) -> Result<()> {
        if !self.daily_available()? {
            self.refresh.yield_to_foreground();
        } else if self.refresh.running.is_none() && self.refresh.wake.is_none() {
            self.refresh.wake = Some(Instant::now());
        }
        Ok(())
    }

    fn dispatch_due(&mut self, now: Timestamp) -> Result<()> {
        self.refresh.wake = None;
        if !self.daily_available()? || self.refresh.running.is_some() {
            return Ok(());
        }
        let snapshot = self.repository.book().current()?;
        let due = snapshot
            .grants()
            .filter_map(|(_, grant)| {
                let ContactKind::Verified(account) = snapshot
                    .contact(grant.contact)
                    .expect("active contact")
                    .kind
                else {
                    return None;
                };
                let at = snapshot
                    .profiles
                    .check(grant.contact)
                    .map(|check| check.next_eligible());
                Some((at, grant.contact, account))
            })
            .min_by_key(|(at, id, _)| (*at, *id));
        let (at, id, account) = due.expect("daily checks require an active verified contact");
        if let Some(time) = at.filter(|time| *time > now) {
            // Recheck the wall clock periodically across system sleep and
            // large clock corrections. Avoid overflow on imported timestamps.
            let delay = Duration::from_secs((time.as_secs() - now.as_secs()).min(60));
            self.refresh.wake = Some(Instant::now() + delay);
            return Ok(());
        }
        let request = Request::new(
            snapshot,
            self.settings.settings().nostr(),
            id,
            account,
            Scope::Daily,
        )?;
        self.start_name_check(request, None)
    }

    pub(super) fn handle_refresh(&mut self, event: Event) -> Result<()> {
        self.handle_refresh_at(event, Timestamp::now())
    }

    pub(super) fn handle_refresh_at(&mut self, event: Event, now: Timestamp) -> Result<()> {
        if !self.settings_available() {
            return Ok(());
        }
        match event {
            Event::Wake => self.dispatch_due(now),
            Event::Completed(generation, completion) => {
                if self.refresh.generation != generation {
                    return Ok(());
                }
                let Some(running) = self.refresh.running.take() else {
                    return Ok(());
                };
                if let Some(id) = running.manual {
                    if !self.friend.finish_name(id) {
                        return Ok(());
                    }
                } else if !self.daily_available()? {
                    return Ok(());
                }
                let contact = completion.contact();
                let book = self.repository.book();
                let result = completion.apply(book, self.settings.settings().nostr(), now);
                self.contacts.reconcile_profiles(book)?;
                let report = match result {
                    Ok(report) => report,
                    Err(_) => {
                        let warning =
                            "Could not save name check cleanly. Verify storage and restart.";
                        self.publish_contacts();
                        if let Some(id) = running.manual {
                            self.emit(UiCommand::Friend(FriendUpdate::Failed(
                                id,
                                warning.into(),
                                vec![],
                            )));
                        } else {
                            self.refresh.pause(warning);
                            self.refresh_profile()?;
                            self.emit(UiCommand::ShowStatus(warning.into()));
                        }
                        return Ok(());
                    }
                };
                self.contacts.set_refresh(contact, report.result);
                self.publish_contacts();
                let summary = match report.result {
                    RefreshResult::Success => "Public profile checked",
                    RefreshResult::Empty => "No profile returned. Any cached name is stale",
                    RefreshResult::Failure => report
                        .warning
                        .unwrap_or("Profile check failed. Any cached name is stale"),
                };
                if let Some(id) = running.manual {
                    let coverage = super::friend::report::coverage(&report.sources);
                    let update = if report.result == RefreshResult::Failure {
                        FriendUpdate::Failed(id, summary.into(), coverage)
                    } else {
                        FriendUpdate::Finished(id, summary.into(), coverage)
                    };
                    self.emit(UiCommand::Friend(update));
                } else if report.result == RefreshResult::Failure
                    || report
                        .sources
                        .iter()
                        .any(|s| !matches!(s.status, SourceStatus::Complete | SourceStatus::Empty))
                {
                    let message = if report.result == RefreshResult::Success {
                        "Public profile checked with partial coverage"
                    } else {
                        summary
                    };
                    self.emit(UiCommand::ShowStatus(format!(
                        "Contact #{} · {message}",
                        contact.get()
                    )));
                }
                Ok(())
            }
        }
    }
}
