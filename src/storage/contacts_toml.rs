//! Read-only v1 contact document codec for migration. The legacy peer parser
//! resolves alternate spellings when merging this list with signed decisions.

use std::{collections::HashSet, path::Path};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::domain::contact::Contact;

#[derive(Deserialize, Serialize)]
struct ContactsFile {
    version: u8,
    contacts: Vec<Contact>,
}

pub(super) fn load(path: &Path) -> Result<Vec<Contact>> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("could not read contacts file {}", path.display()));
        }
    };
    let document: ContactsFile = toml::from_str(&contents)
        .map_err(|_| anyhow::anyhow!("contacts file {} is not valid TOML", path.display()))?;
    if document.version != 1 {
        anyhow::bail!(
            "unsupported contacts file version {} in {}",
            document.version,
            path.display()
        );
    }
    let mut seen = HashSet::new();
    for contact in &document.contacts {
        if !seen.insert(contact.peer_id().as_str()) {
            return Err(super::ProfileIssue::DuplicateContact(path.to_owned()).into());
        }
    }
    Ok(document.contacts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::identity::peer_id_from_secret;

    #[test]
    fn v1_round_trip_and_invalid_documents() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("contacts.toml");
        assert!(load(&path).unwrap().is_empty());
        let peer = peer_id_from_secret(&iroh::SecretKey::generate());
        let raw = format!(
            "version = 1\n\n[[contacts]]\npeer_id = \"{}\"\n",
            peer.as_str()
        );
        std::fs::write(&path, &raw).unwrap();
        let contacts = load(&path).unwrap();
        assert_eq!(contacts, [Contact::new(peer.clone())]);
        assert_eq!(
            toml::to_string_pretty(&ContactsFile {
                version: 1,
                contacts
            })
            .unwrap(),
            raw
        );
        for invalid in [
            "not = [valid".to_owned(),
            "version = 2\ncontacts = []".to_owned(),
            format!("{raw}\n[[contacts]]\npeer_id = \"{}\"\n", peer.as_str()),
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(load(&path).is_err());
        }
    }
}
