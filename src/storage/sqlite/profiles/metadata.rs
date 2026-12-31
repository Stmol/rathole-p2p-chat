//! Authentication covers the entire event. Only the two display labels are
//! interpreted here. Address verification still needs a separate NIP-05 proof.

use std::{fmt, sync::Arc};

use anyhow::{Context, Result, anyhow, ensure};
use nostr::{
    event::{EventId, Kind},
    types::Timestamp,
};
use serde::de::{Deserialize, DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};

use crate::{
    domain::{contact::Alias, identity::AccountId, profile::contains_secret},
    network::discovery::evidence::Evidence,
};

#[derive(Clone, Default, Eq, PartialEq)]
struct Labels {
    name: Option<Alias>,
    display_name: Option<Alias>,
}

impl<'de> Deserialize<'de> for Labels {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let mut labels = Self::default();
        input.deserialize_map(ProfileFields(Some(&mut labels)))?;
        Ok(labels)
    }
}

// Inspect decoded strings before a map can collapse duplicate keys. Nested
// objects may contain their own name fields, but only the root supplies labels.
struct ProfileFields<'a>(Option<&'a mut Labels>);

impl<'de> DeserializeSeed<'de> for ProfileFields<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        input.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ProfileFields<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("public profile data")
    }

    fn visit_map<M: MapAccess<'de>>(mut self, mut fields: M) -> Result<(), M::Error> {
        while let Some(key) = fields.next_key::<String>()? {
            Self(None).visit_str(&key)?;
            let slot = match (self.0.as_deref_mut(), key.as_str()) {
                (Some(labels), "name") => &mut labels.name,
                (Some(labels), "display_name") => &mut labels.display_name,
                _ => {
                    fields.next_value_seed(Self(None))?;
                    continue;
                }
            };
            if slot.is_some() {
                return Err(M::Error::custom("duplicate profile label"));
            }
            let text = fields.next_value::<String>()?;
            Self(None).visit_str(&text)?;
            *slot = Some(Alias::new(text).map_err(M::Error::custom)?);
        }
        Ok(())
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut items: S) -> Result<(), S::Error> {
        while items.next_element_seed(Self(None))?.is_some() {}
        Ok(())
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<(), E> {
        if contains_secret(text) {
            return Err(E::custom("unsafe profile content"));
        }
        Ok(())
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_bool<E: Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
}

/// Canonical signed bytes are retained verbatim, including unknown fields and tags.
/// Debug output must never include the signed payload or display labels.
#[derive(Clone, Eq, PartialEq)]
pub struct Metadata {
    account: AccountId,
    id: EventId,
    created_at: Timestamp,
    labels: Labels,
    json: Arc<str>,
}

impl fmt::Debug for Metadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Metadata")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Metadata {
    pub fn parse(account: AccountId, json: &str) -> Result<Self> {
        let evidence = Evidence::parse(account, json)?;
        let event = evidence.event();
        ensure!(event.kind == Kind::Metadata, "expected kind 0 profile");
        super::seconds(event.created_at).context("invalid profile timestamp")?;
        ensure!(!contains_secret(json), "unsafe profile content");
        let labels = serde_json::from_str(&event.content)
            .map_err(|_| anyhow!("invalid profile object or display labels"))?;
        Ok(Self {
            account,
            id: event.id,
            created_at: event.created_at,
            labels,
            json: Arc::from(json),
        })
    }

    pub fn account(&self) -> AccountId {
        self.account
    }
    pub fn id(&self) -> EventId {
        self.id
    }
    pub fn created_at(&self) -> Timestamp {
        self.created_at
    }
    pub fn name(&self) -> Option<&str> {
        self.labels.name.as_ref().map(Alias::as_str)
    }
    pub fn display_name(&self) -> Option<&str> {
        self.labels.display_name.as_ref().map(Alias::as_str)
    }
    pub fn json(&self) -> &str {
        &self.json
    }
}
