//! Transient Profile state. A request survives only in the overlay that issued
//! it. The session, not this presentation, owns the single-use consent.
use super::TextEditor;
use crate::domain::{
    account_profile::{
        ProfileIntent, ProfileRole, ProfileView, PublicationPreview, PublishId, Retry, ShareId,
    },
    nostr::{Relay, RelayHint},
    profile::PublicProfile,
};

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
    Publish {
        targets: Vec<Relay>,
        retry: Retry,
    },
    ShareReview(ShareId, PublicProfile),
    PublishReview(PublishId, PublicationPreview),
    Stop,
}
impl Page {
    pub fn review(&self) -> bool {
        matches!(
            self,
            Self::ShareReview(..) | Self::PublishReview(..) | Self::Stop
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Control {
    Edit,
    Copy,
    Share,
    Publish,
    Stop,
    Save,
    SaveAndPublish,
    Hint(usize),
    Target(usize),
    ToggleRetry,
    ReviewShare,
    ReviewPublication,
}

/// Only a rendered frame can enable an action. Reflow restarts long reviews.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Viewport {
    pub width: usize,
    pub height: usize,
    pub offset: usize,
    pub max: usize,
    pub enabled: bool,
}

#[derive(Debug)]
pub(crate) struct ProfileState {
    pub page: Page,
    pub selected: usize,
    pub pending: Option<ProfileIntent>,
    pub notice: Option<&'static str>,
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

    pub fn editing(&self) -> bool {
        matches!(self.page, Page::Name { .. }) && self.selected == 0 && self.pending.is_none()
    }

    pub fn stopping(&self) -> bool {
        matches!(self.pending, Some(ProfileIntent::Stop(_)))
    }

    pub fn controls(&self, view: &ProfileView) -> Vec<Control> {
        use Control::*;
        let owner = view.role == ProfileRole::Primary;
        let mut controls = Vec::new();
        match &self.page {
            Page::Home => {
                controls.extend([Edit, Copy, Share]);
                if owner {
                    controls.push(Publish);
                    if view.publication.is_some() {
                        controls.push(Stop);
                    }
                }
            }
            Page::Name { welcome, .. } => {
                controls.push(Save);
                if *welcome && owner && view.publication.is_none() && !view.targets.is_empty() {
                    controls.push(SaveAndPublish);
                }
            }
            Page::Share(_) => {
                controls.push(Copy);
                controls.extend((0..view.hints.len()).map(Hint));
                if !view.hints.is_empty() {
                    controls.push(ReviewShare);
                }
            }
            Page::Publish { .. } if owner && !view.targets.is_empty() => {
                controls.extend((0..view.targets.len()).map(Target));
                controls.extend([ToggleRetry, ReviewPublication]);
            }
            Page::UnsafeName
            | Page::Publish { .. }
            | Page::ShareReview(..)
            | Page::PublishReview(..)
            | Page::Stop => {}
        }
        controls
    }
}
