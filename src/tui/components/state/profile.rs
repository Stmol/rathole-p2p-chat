//! Transient Profile state. A request survives only in the overlay that issued
//! it. The session, not this presentation, owns the single-use consent.
use super::TextEditor;
use crate::domain::{
    account_profile::{
        Kind, ProfileIntent, ProfileRole, ProfileView, PublicationChoice, PublicationPreview,
        PublicationTargets, PublishId, RefreshId, Retry, ShareId,
    },
    nostr::{Relay, RelayHint},
    profile::{PublicProfile, public_name},
};
use crate::tui::components::form::Viewport;

#[derive(Debug)]
pub(crate) enum Page {
    Home,
    Name {
        welcome: bool,
        editor: TextEditor,
    },
    /// Discard the editor and quarantine any trailing keystrokes or paste.
    UnsafeName,
    Share(Vec<RelayHint>),
    Daily(Vec<Relay>),
    DailyReview(RefreshId, Vec<Relay>),
    StopDaily,
    Publish(PublicationDraft),
    Sources(PublicationChoice),
    ShareReview(ShareId, PublicProfile),
    PublishReview(PublishId, PublicationPreview),
    Stop(Kind),
}
impl Page {
    pub fn review(&self) -> bool {
        matches!(
            self,
            Self::ShareReview(..)
                | Self::PublishReview(..)
                | Self::Sources(_)
                | Self::Stop(_)
                | Self::DailyReview(..)
                | Self::StopDaily
        )
    }
}

/// Turning off one event drops its destinations and retry preference.
#[derive(Debug, Default)]
pub(crate) struct PublicationDraft {
    pub editor: TextEditor,
    pub name: Option<PublicationTargets>,
    pub devices: Option<PublicationTargets>,
}

impl PublicationDraft {
    pub fn targets(&self, kind: Kind) -> &Option<PublicationTargets> {
        match kind {
            Kind::Metadata => &self.name,
            Kind::Roster => &self.devices,
        }
    }

    pub fn targets_mut(&mut self, kind: Kind) -> &mut Option<PublicationTargets> {
        match kind {
            Kind::Metadata => &mut self.name,
            Kind::Roster => &mut self.devices,
        }
    }

    pub fn toggle(&mut self, kind: Kind) {
        let selection = self.targets_mut(kind);
        *selection = selection.is_none().then(|| PublicationTargets {
            relays: vec![],
            retry: Retry::Once,
        });
    }

    pub fn choice(&self) -> Result<PublicationChoice, &'static str> {
        if self.name.is_none() && self.devices.is_none() {
            return Err("Select a public name or device list.");
        }
        let name = if let Some(targets) = &self.name {
            let name =
                public_name(self.editor.text().into()).map_err(|_| "Enter a valid public name.")?;
            if targets.relays.is_empty() {
                return Err("Select a relay for the public name.");
            }
            Some((name, targets.clone()))
        } else {
            None
        };
        if self
            .devices
            .as_ref()
            .is_some_and(|targets| targets.relays.is_empty())
        {
            return Err("Select a relay for the device list.");
        }
        Ok(PublicationChoice {
            name,
            devices: self.devices.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Control {
    Edit,
    Copy,
    Share,
    Daily,
    DailyRelay(usize),
    ReviewDaily,
    StopDaily,
    Publish,
    Stop(Kind),
    Save,
    Hint(usize),
    Toggle(Kind),
    DraftName,
    Target(Kind, usize),
    ToggleRetry(Kind),
    ReviewShare,
    ReviewPublication,
}

/// Keep session errors separate from guidance about the next local action.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Notice {
    Message(&'static str),
    PreparationFailed(&'static str),
}

impl From<&'static str> for Notice {
    fn from(message: &'static str) -> Self {
        Self::Message(message)
    }
}

#[derive(Debug)]
pub(crate) struct ProfileState {
    pub page: Page,
    pub selected: usize,
    pub pending: Option<ProfileIntent>,
    pub notice: Option<Notice>,
    pub viewport: Option<Viewport>,
    pub scroll: Option<usize>,
}
impl ProfileState {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            selected: 0,
            pending: None,
            notice: None,
            viewport: None,
            scroll: None,
        }
    }

    pub fn editing(&self, view: &ProfileView) -> bool {
        self.pending.is_none()
            && matches!(
                self.controls(view).get(self.selected),
                Some(Control::Save | Control::DraftName)
            )
    }

    pub fn committing(&self) -> bool {
        matches!(
            self.pending,
            Some(
                ProfileIntent::Stop(..)
                    | ProfileIntent::StopRefresh(_)
                    | ProfileIntent::ConfirmRefresh(..)
            )
        )
    }

    pub fn needs_cancel(&self) -> bool {
        self.pending.is_some() || self.page.review()
    }

    pub fn controls(&self, view: &ProfileView) -> Vec<Control> {
        use Control::*;
        let owner = view.role == ProfileRole::Primary;
        let can_publish = owner && view.publication_pause.is_none();
        let mut controls = Vec::new();
        match &self.page {
            Page::Home => {
                controls.extend([Edit, Copy, Share]);
                if view.refresh_pause.is_none() && !view.sources.is_empty() {
                    controls.push(Daily);
                }
                if !view.refresh_relays.is_empty() {
                    controls.push(StopDaily);
                }
                if can_publish {
                    controls.push(Publish);
                }
                if owner && view.metadata.is_some() {
                    controls.push(Stop(Kind::Metadata));
                }
                if owner && view.publication.is_some() {
                    controls.push(Stop(Kind::Roster));
                }
            }
            Page::Name { welcome, .. } => {
                controls.push(Save);
                if *welcome
                    && can_publish
                    && view.publication.is_none()
                    && view.metadata.is_none()
                    && !view.targets.is_empty()
                {
                    controls.push(Publish);
                }
            }
            Page::Share(_) => {
                controls.push(Copy);
                controls.extend((0..view.hints.len()).map(Hint));
                if !view.hints.is_empty() {
                    controls.push(ReviewShare);
                }
            }
            Page::Daily(_) => {
                controls.extend((0..view.sources.len()).map(DailyRelay));
                controls.push(ReviewDaily);
            }
            Page::Publish(draft) if can_publish && !view.targets.is_empty() => {
                controls.extend([Toggle(Kind::Metadata), Toggle(Kind::Roster)]);
                for kind in [Kind::Metadata, Kind::Roster] {
                    if draft.targets(kind).is_some() {
                        if kind == Kind::Metadata {
                            controls.push(DraftName);
                        }
                        controls.extend((0..view.targets.len()).map(|index| Target(kind, index)));
                        controls.push(ToggleRetry(kind));
                    }
                }
                controls.push(ReviewPublication);
            }
            Page::UnsafeName
            | Page::DailyReview(..)
            | Page::StopDaily
            | Page::Publish(_)
            | Page::Sources(_)
            | Page::ShareReview(..)
            | Page::PublishReview(..)
            | Page::Stop(_) => {}
        }
        controls
    }
}
