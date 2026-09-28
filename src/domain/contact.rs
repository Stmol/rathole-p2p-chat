use serde::{Deserialize, Serialize};

use super::identity::PeerId;

/// A local contact addressed solely by [`PeerId`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Contact {
    peer_id: PeerId,
}

impl Contact {
    pub fn new(peer_id: PeerId) -> Self {
        Self { peer_id }
    }

    pub fn peer_id(&self) -> &PeerId {
        &self.peer_id
    }
}
