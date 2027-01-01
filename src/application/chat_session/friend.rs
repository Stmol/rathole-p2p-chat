//! Exactly one live search or decision per session. Dropping the pinned
//! network future closes its sockets. A detached response has no authority
//! until both its request and the contact book accept it.
pub(super) mod report;
use crate::application::discovery::refresh::{Request, Scope};

use super::{
    ContactEdit, ContactRepository, Contacts, PersistError, SessionRuntime, UiCommand,
    replace_contacts,
};
use crate::{
    application::discovery::lookup::{
        Completion, Decision, Search,
        names::{IndexCompletion, IndexPreview, Matches},
    },
    domain::{
        contact::{ApprovalAction, ApprovalRefusal, ContactId, KeyConfirmation},
        friend::{
            Address, Destinations, FriendId, FriendIntent, FriendUpdate, LookupMode, NameQuery,
        },
        nostr::RelayHint,
        profile::contains_secret,
    },
};
use anyhow::Result;
use futures_util::TryFutureExt;
use std::{future::pending, pin::Pin};

pub(super) enum Reply {
    Account(Completion),
    Index(IndexCompletion),
}

type Lookup = Pin<Box<dyn Future<Output = Result<Reply>> + Send + Sync>>;

enum Phase {
    Preview(Box<Search>),
    Indexes(IndexPreview),
    Candidates(Matches),
    NamePreview(Request),
    NameRunning,
    Running(Lookup, Option<Recheck>),
    Review(Box<Decision>),
}

struct Recheck {
    contact: ContactId,
    name: String,
}

#[derive(Default)]
pub(super) struct FriendSession {
    #[cfg(test)]
    pub(super) resolver: Option<FixtureResolver>,
    latest: Option<FriendId>,
    active: Option<(FriendId, Phase)>,
}

#[cfg(test)]
pub(super) enum FixtureResolver {
    Mapping(crate::domain::identity::AccountId),
    Timeout,
}

impl FriendSession {
    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub(super) fn reading_profile(&self) -> bool {
        matches!(
            &self.active,
            Some((_, Phase::NameRunning | Phase::Running(..)))
        )
    }
    pub(super) fn finish_name(&mut self, id: FriendId) -> bool {
        if matches!(&self.active,Some((active,Phase::NameRunning)) if *active == id) {
            self.active = None;
            true
        } else {
            false
        }
    }
    pub(super) async fn next(&mut self) -> (FriendId, Result<Reply>) {
        match &mut self.active {
            Some((id, Phase::Running(work, _))) => (*id, work.await),
            _ => pending().await,
        }
    }

    fn take(&mut self, id: FriendId) -> Option<Phase> {
        self.active
            .take_if(|(current, _)| *current == id)
            .map(|(_, phase)| phase)
    }
}

impl<R: ContactRepository> SessionRuntime<R> {
    fn notify_friend(&self, update: FriendUpdate) {
        self.emit(UiCommand::Friend(update));
    }
    fn refuse(&self, id: FriendId, reason: &str) {
        self.notify_friend(FriendUpdate::Failed(id, reason.into(), vec![]));
    }
    pub(super) fn invalidate_friend(&mut self, reason: &str) {
        if let Some((id, _)) = self.friend.active.take() {
            self.refresh.cancel();
            self.repository.book().cancel_lookup();
            self.refuse(id, reason);
        }
    }

    pub(super) async fn handle_friend(&mut self, intent: FriendIntent) -> Result<()> {
        use FriendIntent::*;
        let id = intent.id();
        if !matches!(intent, Cancel(_) | Copy(..) | Rename(..)) && !self.settings_available() {
            self.refuse(id, "Settings unavailable. Search paused until restart");
            return Ok(());
        }
        match intent {
            Cancel(_) => {
                if self.friend.take(id).is_some() {
                    self.refresh.cancel();
                    self.repository.book().cancel_lookup();
                }
                return Ok(());
            }
            Search(_, hints) => {
                self.dispatch_search(id, hints);
                return Ok(());
            }
            SearchNames(_, selected) => {
                let Some(Phase::Indexes(preview)) = self.friend.take(id) else {
                    self.refuse(id, "Review index destinations again");
                    return Ok(());
                };
                match preview.approve(self.repository.book(), selected) {
                    Ok(search) => {
                        let work = Box::pin(search.run().map_ok(Reply::Index));
                        self.friend.active = Some((id, Phase::Running(work, None)));
                    }
                    Err(_) => self.refuse(id, "Index selection invalid or changed. Review again"),
                }
                return Ok(());
            }
            SelectCandidate(_, account) => {
                let Some(Phase::Candidates(matches)) = self.friend.take(id) else {
                    self.refuse(id, "Results no longer active. Search again");
                    return Ok(());
                };
                let result = matches.select(self.repository.book(), account);
                self.preview_friend(id, result);
                return Ok(());
            }
            Confirm(_, action, key) => {
                return self.confirm_friend(id, action, key).await;
            }
            _ => {}
        }
        if self.friend.latest.is_some_and(|last| id <= last) {
            self.refuse(id, "Obsolete friend request");
            return Ok(());
        }
        self.friend.latest = Some(id);
        self.invalidate_friend("Request replaced. Search again");
        match intent {
            Preview(_, input) if NameQuery::reserved(input.as_str()) => {
                let result = self.repository.book().preview_search(input.as_str());
                self.preview_friend(id, result);
            }
            Preview(_, input) => {
                let Ok(query) = NameQuery::parse(input.as_str()) else {
                    self.refuse(id, "Invalid or unsafe name. Check the public identifier");
                    return Ok(());
                };
                let Ok(preview) = IndexPreview::new(self.repository.book(), query.clone()) else {
                    self.refuse(id, "Cannot read search settings");
                    return Ok(());
                };
                let options = preview.options();
                if options.is_empty() {
                    self.refuse(id, "No indexes available. Enable Search in Relays > Nostr.");
                    return Ok(());
                }
                self.friend.active = Some((id, Phase::Indexes(preview)));
                self.notify_friend(FriendUpdate::Indexes(id, query, options));
            }
            Refresh(_, contact) => {
                if let Some(account) = self.contacts.account(contact) {
                    let result = self.repository.book().preview_search(&account.npub());
                    self.preview_friend(id, result);
                } else {
                    self.refuse(id, "Friend no longer available");
                }
            }
            RefreshName(_, contact, account) => {
                let snapshot = self.repository.book().current()?;
                let Ok(request) = Request::new(
                    snapshot,
                    self.settings.settings().nostr(),
                    contact,
                    account,
                    Scope::Manual,
                ) else {
                    self.refuse(
                        id,
                        "Check active friend and enable a search relay in Relays > Nostr.",
                    );
                    return Ok(());
                };
                let view = Destinations {
                    mode: LookupMode::ProfileOnly,
                    account: Some(account),
                    name: None,
                    configured: request.relays().to_vec(),
                    hints: vec![],
                };
                self.friend.active = Some((id, Phase::NamePreview(request)));
                self.notify_friend(FriendUpdate::Destinations(id, view));
            }
            Recheck(_, contact) => {
                let result = self.repository.book().preview_refresh(contact);
                self.preview_friend(id, result);
            }
            Copy(_, contact, expected) => {
                if self.contacts.account(contact) != Some(expected) {
                    self.refuse(id, "Friend changed. Nothing copied");
                } else if self.profile.copy_account(expected).is_err() {
                    self.refuse(id, "Could not copy Nostr ID");
                } else {
                    self.notify_friend(FriendUpdate::Finished(
                        id,
                        "Nostr ID copied".into(),
                        vec![],
                    ));
                }
            }
            Rename(_, contact, alias) => {
                if !self.contacts.contains(contact) {
                    self.refuse(id, "Contact no longer available");
                    return Ok(());
                }
                let edit = match alias {
                    Some(value) if contains_secret(value.as_str()) => {
                        self.refuse(id, "Do not enter a secret as an alias");
                        return Ok(());
                    }
                    Some(value) => ContactEdit::Rename(contact, value),
                    None => ContactEdit::ClearAlias(contact),
                };
                self.save_friend(
                    id,
                    |repository| repository.apply(edit),
                    None,
                    "Local alias updated",
                )
                .await?;
            }
            Cancel(_) | Search(..) | SearchNames(..) | SelectCandidate(..) | Confirm(..) => {
                unreachable!("continuation already handled")
            }
        }
        Ok(())
    }

    fn preview_friend(&mut self, id: FriendId, search: Result<Search>) {
        let Ok(search) = search else {
            self.refuse(
                id,
                "Cannot preview search. Check the public identifier and search settings",
            );
            return;
        };
        let configured = search.destinations().to_vec();
        let hints = search
            .hints()
            .iter()
            .filter(|hint| {
                !configured
                    .iter()
                    .any(|relay| relay.url() == hint.relay().url())
            })
            .cloned()
            .collect();
        let view = Destinations {
            mode: if search.candidate().is_some() {
                LookupMode::Candidate
            } else {
                LookupMode::Direct
            },
            account: search.candidate().or_else(|| search.pinned_account()),
            name: search.name().map(str::to_owned),
            configured,
            hints,
        };
        self.friend.active = Some((id, Phase::Preview(Box::new(search))));
        self.notify_friend(FriendUpdate::Destinations(id, view));
    }

    fn dispatch_search(&mut self, id: FriendId, hints: Vec<RelayHint>) {
        let phase = self.friend.take(id);
        if let Some(Phase::NamePreview(request)) = phase {
            if !hints.is_empty() || self.start_name_check(request, Some(id)).is_err() {
                self.refuse(id, "Name check changed. Review destinations again.");
            } else {
                self.friend.active = Some((id, Phase::NameRunning));
            }
            return;
        }
        let Some(Phase::Preview(mut search)) = phase else {
            self.refuse(id, "Request changed. Review destinations again");
            return;
        };
        if search.check(self.repository.book()).is_err() {
            self.refuse(
                id,
                "Search policy changed or unavailable. Review destinations again",
            );
            return;
        }
        for hint in hints {
            let Some(index) = search.hints().iter().position(|offer| offer == &hint) else {
                self.refuse(id, "Unrecognized relay hint");
                return;
            };
            if search.approve_hint(index).is_err() {
                self.refuse(id, "Too many or duplicate search relays");
                return;
            }
        }
        if search.destinations().is_empty() {
            self.refuse(
                id,
                "No search relays selected. Enable search in Relays > Nostr.",
            );
            return;
        }
        let refresh = search.recheck().map(|(contact, name)| {
            self.contacts
                .address(contact, Some(Address::Unavailable(name.to_owned())));
            self.publish_contacts();
            Recheck {
                contact,
                name: name.to_owned(),
            }
        });
        let expected = search.pinned_account();
        let run = || -> Lookup {
            #[cfg(test)]
            match self.friend.resolver.take() {
                Some(FixtureResolver::Mapping(key)) => {
                    return Box::pin(search.resolve_fixture(key).map_ok(Reply::Account));
                }
                Some(FixtureResolver::Timeout) => {
                    return Box::pin(search.timeout_fixture().map_ok(Reply::Account));
                }
                None => {}
            }
            Box::pin(search.run(expected).map_ok(Reply::Account))
        };
        self.friend.active = Some((id, Phase::Running(run(), refresh)));
    }

    async fn confirm_friend(
        &mut self,
        id: FriendId,
        action: ApprovalAction,
        key: KeyConfirmation,
    ) -> Result<()> {
        let Some(Phase::Review(decision)) = self.friend.take(id) else {
            self.refuse(id, "Review no longer active. Search again");
            return Ok(());
        };
        let preview = decision.preview();
        let binding = preview.name.clone().map(|name| (preview.account, name));
        let message = match action {
            ApprovalAction::Add => "Friend added",
            ApprovalAction::Link(_) => "Contact linked",
            ApprovalAction::Update(_) => "Device permissions updated",
            ApprovalAction::AlreadyAdded(_) => "Already added. Address verified",
        };
        self.save_friend(
            id,
            |repository| {
                let book = repository.book();
                let warning = decision.commit(book, action, key)?;
                Ok((
                    Contacts::from_snapshot(book.current().map_err(PersistError::Stop)?),
                    warning,
                ))
            },
            binding,
            message,
        )
        .await
    }

    async fn save_friend(
        &mut self,
        id: FriendId,
        edit: impl FnOnce(&mut R) -> Result<(Contacts, Option<anyhow::Error>), PersistError>,
        binding: Option<(crate::domain::identity::AccountId, String)>,
        message: &str,
    ) -> Result<()> {
        match replace_contacts(
            &self.transport,
            &mut self.repository,
            &mut self.contacts,
            edit,
        )
        .await
        {
            Ok(applied) => {
                if let Some((account, name)) = binding {
                    self.contacts.verified_address(account, name);
                }
                self.publish_contacts();
                let warnings =
                    applied.warnings(|_| "Verified saved change after a write error".into());
                self.notify_friend(FriendUpdate::Finished(id, message.into(), warnings));
            }
            Err(PersistError::Unchanged(error)) => {
                let reason = ApprovalRefusal::classify(&error);
                if reason == ApprovalRefusal::Other {
                    self.refuse(
                        id,
                        "Could not save contact. No permissions changed. Review again",
                    );
                } else {
                    self.refuse(id, &reason.to_string());
                }
            }
            Err(PersistError::Stop(error)) => return Err(error),
        }
        Ok(())
    }
}
