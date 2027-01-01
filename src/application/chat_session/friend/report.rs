//! Translate only known local categories. Operator responses, endpoint
//! identifiers, filesystem paths and malformed identifiers stay out of views.
use super::*;
use crate::{
    application::discovery::lookup::Outcome,
    invitation::{Expired, KIND},
    network::discovery::{Source, SourceStatus, evidence::SelectionFailure},
    storage::sqlite::{Snapshot, UncertainCommit},
};

impl Recheck {
    fn reassignment(&self) -> String {
        format!(
            "Warning: {} was reassigned and removed from contact #{}. Original key and permissions unchanged.",
            self.name,
            self.contact.get()
        )
    }

    fn reconciled(&self, snapshot: &Snapshot, error: &anyhow::Error) -> Option<String> {
        let failed = error.downcast_ref::<UncertainCommit>()?;
        (&failed.proposed == snapshot
            && !snapshot
                .discovery
                .evidence
                .bindings
                .contains_key(&self.contact))
        .then(|| {
            format!(
                "{} Removal verified after write error.",
                self.reassignment()
            )
        })
    }
}

pub(in crate::application::chat_session) fn coverage(sources: &[Source]) -> Vec<String> {
    let mut lines = Vec::new();
    if sources
        .iter()
        .any(|source| !matches!(source.status, SourceStatus::Complete | SourceStatus::Empty))
    {
        lines.push("Partial coverage. Other sources may have newer records".into());
    }
    for source in sources {
        let kind = if source.kind == KIND {
            "Devices"
        } else {
            "Profile"
        };
        let status = match source.status {
            SourceStatus::Complete => "complete",
            SourceStatus::Empty => "no record",
            SourceStatus::Incomplete(_) => "incomplete",
            SourceStatus::InvalidSignature => "invalid signature or event ID",
            SourceStatus::Invalid(_) => "invalid response",
            SourceStatus::Unsupported => "name search unsupported",
            SourceStatus::Unavailable(_) => "unavailable",
        };
        lines.push(format!("{} · {kind}: {status}", source.relay.as_str()));
    }
    lines
}

fn reason(error: &anyhow::Error, sources: &[Source]) -> String {
    if error.is::<Expired>() {
        return "Publication expired. Ask the owner to renew it".into();
    }
    if let Some(reason) = error.downcast_ref::<SelectionFailure>() {
        return match reason {
            SelectionFailure::IncompleteProfile | SelectionFailure::IncompleteRoster => {
                "Incomplete evidence. Latest signed record not confirmed"
            }
            SelectionFailure::Missing
                if sources
                    .iter()
                    .all(|s| matches!(s.status, SourceStatus::Unavailable(_))) =>
            {
                "Search relays unavailable"
            }
            SelectionFailure::Missing => "No confirmed device record on selected relays",
            SelectionFailure::Conflict => {
                "Conflicting signed records. Ask the owner for a newer publication"
            }
        }
        .into();
    }
    match ApprovalRefusal::classify(error) {
        ApprovalRefusal::Other => {
            "Invalid or missing signed evidence. Check the identifier with your friend".into()
        }
        refusal => refusal.to_string(),
    }
}

impl<R: ContactRepository> SessionRuntime<R> {
    fn complete_index(&mut self, id: FriendId, completion: IndexCompletion) {
        let Ok(report) = completion.finish(self.repository.book()) else {
            self.refuse(id, "Search settings changed or unavailable. Search again");
            return;
        };
        let mut lines = coverage(&report.sources);
        if report.rejected > 0 {
            lines.push(format!(
                "Excluded {} unsafe, stale or unconfirmed profiles",
                report.rejected
            ));
        }
        let candidates = report.matches.candidates();
        let update = if !candidates.is_empty() {
            self.friend.active = Some((id, Phase::Candidates(report.matches)));
            FriendUpdate::Candidates(id, candidates, lines)
        } else if report.rejected > 0
            || report.sources.iter().any(|source| {
                !matches!(source.status, SourceStatus::Complete | SourceStatus::Empty)
            })
        {
            FriendUpdate::Failed(
                id,
                "No confirmed matches. Check search coverage".into(),
                lines,
            )
        } else {
            FriendUpdate::Finished(
                id,
                "No matching public names on selected relays".into(),
                lines,
            )
        };
        self.notify_friend(update);
    }

    pub(in crate::application::chat_session) fn complete_friend(
        &mut self,
        (id, result): (FriendId, Result<Reply>),
    ) -> Result<()> {
        if !self.settings_available() {
            return Ok(());
        }
        let Some(Phase::Running(_, refresh)) = self.friend.take(id) else {
            return Ok(());
        };
        let Ok(completion) = result else {
            self.refuse(
                id,
                if refresh.is_some() {
                    "Verification unavailable. Search cancelled or profile limit reached"
                } else {
                    "Search failed. Check the address, search settings and evidence capacity"
                },
            );
            return Ok(());
        };
        let completion = match completion {
            Reply::Index(index) => {
                self.complete_index(id, index);
                return Ok(());
            }
            Reply::Account(account) => account,
        };
        let book = self.repository.book();
        let result = completion.apply(book);
        let snapshot = book.current()?;
        // A reconciled write can have committed a profile or binding even
        // when the overall operation reports an error.
        self.contacts.reconcile_profiles(book)?;
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                let warning = refresh.and_then(|target| target.reconciled(snapshot, &error));
                self.publish_contacts();
                self.refuse(id, warning.as_deref().unwrap_or(
                "Could not apply search. Check settings and stored evidence, then search again"
            ));
                return Ok(());
            }
        };
        if let Some(contact) = report.confirmed_profile {
            self.contacts
                .set_refresh(contact, crate::domain::friend::RefreshResult::Success);
        }
        let mut lines = coverage(&report.sources);
        if let Some(warning) = report.profile_warning {
            lines.push(warning.into());
        }
        let update = match report.outcome {
            Outcome::Search(result) => match result.and_then(|review| review.decision()) {
                Ok(decision) => {
                    let preview = decision.preview();
                    if matches!(preview.action, ApprovalAction::AlreadyAdded(_))
                        && preview.name.is_none()
                    {
                        FriendUpdate::Finished(id, "Already added".into(), lines)
                    } else {
                        let preview = preview.clone();
                        self.friend.active = Some((id, Phase::Review(Box::new(decision))));
                        FriendUpdate::Review(id, preview, lines)
                    }
                }
                Err(error) => FriendUpdate::Failed(id, reason(&error, &report.sources), lines),
            },
            Outcome::Verified(contact) => {
                let name = book.bound_name(contact)?.expect("just verified address");
                self.contacts
                    .address(contact, Some(Address::Verified(name.into())));
                FriendUpdate::Finished(id, "Address verified".into(), lines)
            }
            Outcome::Unavailable(_, _) => FriendUpdate::Failed(
                id,
                "Verification unavailable. Address retained without verification".into(),
                lines,
            ),
            Outcome::Reassigned(contact) => {
                let target = refresh.expect("reassignment requires a pinned address");
                assert_eq!(contact, target.contact);
                FriendUpdate::Finished(id, target.reassignment(), lines)
            }
        };
        self.publish_contacts();
        self.notify_friend(update);
        Ok(())
    }
}

#[test]
fn only_verified_removal_after_commit_error_names_the_original_address_and_contact() {
    use crate::{
        application::contacts::ContactBook,
        invitation::VerifiedInvitation,
        network::{discovery::evidence::Evidence, nip05::Identifier},
        storage::{ProfileLock, StorageProfile, sqlite::evidence::Binding},
    };
    use nostr::{
        event::{EventBuilder, FinalizeEvent, Kind},
        key::Keys,
        types::Timestamp,
    };
    let home = tempfile::tempdir().unwrap();
    let lock = ProfileLock::acquire(home.path()).unwrap();
    let mut book = ContactBook::open_locked(StorageProfile::DevFile, lock).unwrap();
    let keys = Keys::generate();
    let now = Timestamp::now();
    let roster = VerifiedInvitation::issue(&keys, &iroh::SecretKey::generate(), now).unwrap();
    let account = roster.account();
    book.offline(|db, _| db.accept(roster.clone().confirm(account, now)?, |_, _| Ok(())))
        .unwrap();
    let contact = book.owner(roster.primary()).unwrap().unwrap().contact;
    let name = "amy@example.test";
    let profile = EventBuilder::new(
        Kind::Metadata,
        serde_json::json!({"nip05":name}).to_string(),
    )
    .finalize(&keys)
    .unwrap();
    let binding = Binding {
        account,
        name: Identifier::parse(name).unwrap(),
        proof: Evidence::parse(account, &serde_json::to_string(&profile).unwrap()).unwrap(),
    };
    book.offline(|db, snapshot| db.set_binding(snapshot, contact, Some(&binding)))
        .unwrap();
    let before = book.current().unwrap().clone();
    let target = Recheck {
        contact,
        name: name.into(),
    };
    let error = book
        .offline(|db, snapshot| {
            let proposed = db.set_binding(snapshot, contact, None)?;
            Err(UncertainCommit {
                proposed,
                source: rusqlite::Error::InvalidQuery,
            }
            .into())
        })
        .unwrap_err();
    assert!(target.reconciled(&before, &error).is_none());
    let warning = target.reconciled(book.current().unwrap(), &error).unwrap();
    assert!(warning.contains(name) && warning.contains(&format!("contact #{}", contact.get())));
    assert!(warning.contains("verified after write error"));
}
