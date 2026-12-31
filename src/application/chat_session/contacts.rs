//! Chat authorizes a device operation against the last committed grant.
//! A verified contact survives removing its last grant.

use crate::{
    application::contacts::{ContactBook, WriteFailure},
    domain::{contact::Contact, identity::PeerId},
    storage::sqlite::Edit,
};

pub(crate) trait ContactRepository {
    fn removal(&self, contact: &Contact) -> anyhow::Result<Edit>;
    fn apply(&mut self, edit: Edit) -> Result<(Vec<Contact>, Option<anyhow::Error>), WriteFailure>;
}

impl ContactRepository for ContactBook {
    fn removal(&self, contact: &Contact) -> anyhow::Result<Edit> {
        let grant = self
            .owner(contact.peer_id())?
            .expect("contact must have a committed grant");
        Ok(match contact.account_id() {
            Some(_) => Edit::Remove(grant.id),
            None => Edit::RemoveContact(grant.contact),
        })
    }

    fn apply(&mut self, edit: Edit) -> Result<(Vec<Contact>, Option<anyhow::Error>), WriteFailure> {
        let warning = self.write(|db, expected| db.apply(expected, edit))?;
        Ok((
            self.current().map_err(WriteFailure::Stop)?.contacts(),
            warning,
        ))
    }
}

pub(super) fn peers(contacts: &[Contact]) -> Vec<PeerId> {
    contacts
        .iter()
        .map(|contact| contact.peer_id().clone())
        .collect()
}
