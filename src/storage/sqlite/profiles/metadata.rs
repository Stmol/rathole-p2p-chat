//! Authentication covers the entire event. Only the two display labels are
//! interpreted here. Address verification still needs a separate NIP-05 proof.

use std::{collections::HashSet, fmt, sync::Arc};

use anyhow::{Context, Result, anyhow, ensure};
use nostr::{
    event::{EventId, Kind},
    types::Timestamp,
};
use serde::de::{Deserialize, DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};

use crate::{
    domain::{
        contact::Alias,
        identity::AccountId,
        profile::{can_display_publicly, contains_secret, has_secret_prefix},
    },
    network::{discovery::evidence::Evidence, nip05::Identifier},
};

#[derive(Clone, Default, Eq, PartialEq)]
struct Labels {
    name: Option<Alias>,
    display_name: Option<Alias>,
    duplicate_fields: bool,
}

impl<'de> Deserialize<'de> for Labels {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let mut labels = Self::default();
        let mut duplicate_fields = false;
        input.deserialize_map(ProfileFields(
            Scope::Labels(&mut labels),
            &mut duplicate_fields,
        ))?;
        labels.duplicate_fields = duplicate_fields;
        Ok(labels)
    }
}

// Inspect decoded strings before a map can collapse duplicate keys. Nested
// objects may contain their own name fields, but only the root supplies labels.
enum Scope<'a> {
    Labels(&'a mut Labels),
    Evidence,
    Address,
    Nested,
}

struct ProfileFields<'a>(Scope<'a>, &'a mut bool);

fn short_public_address(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    has_secret_prefix(local)
        && local.len() < AccountId::NPUB_LEN
        && !contains_secret(domain)
        && Identifier::parse(text).is_ok()
}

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
        let mut keys = HashSet::new();
        while let Some(key) = fields.next_key::<String>()? {
            ProfileFields(Scope::Nested, self.1).visit_str(&key)?;
            if !keys.insert(key.clone()) {
                *self.1 = true;
            }
            let slot = match (&mut self.0, key.as_str()) {
                (Scope::Labels(labels), "name") => &mut labels.name,
                (Scope::Labels(labels), "display_name") => &mut labels.display_name,
                (Scope::Labels(_) | Scope::Evidence, "nip05") => {
                    fields.next_value_seed(ProfileFields(Scope::Address, self.1))?;
                    continue;
                }
                _ => {
                    fields.next_value_seed(ProfileFields(Scope::Nested, self.1))?;
                    continue;
                }
            };
            if slot.is_some() {
                return Err(M::Error::custom("duplicate profile label"));
            }
            let text = fields.next_value::<String>()?;
            ProfileFields(Scope::Nested, self.1).visit_str(&text)?;
            *slot = Some(Alias::new(text).map_err(M::Error::custom)?);
        }
        Ok(())
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut items: S) -> Result<(), S::Error> {
        while items
            .next_element_seed(ProfileFields(Scope::Nested, self.1))?
            .is_some()
        {}
        Ok(())
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<(), E> {
        if contains_secret(text)
            && !(matches!(self.0, Scope::Address) && short_public_address(text))
        {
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
    fn check_tags(proof: &Evidence) -> Result<()> {
        ensure!(
            !proof
                .event()
                .tags
                .iter()
                .flat_map(|tag| tag.as_slice())
                .any(|field| contains_secret(field)),
            "unsafe profile tags"
        );
        Ok(())
    }

    /// Malformed bodies still block stale updates. Never store key material
    /// from signed extensions, including escaped strings or duplicate fields.
    pub(crate) fn check_evidence(proof: &Evidence) -> Result<()> {
        Self::check_tags(proof)?;
        let content = &proof.event().content;
        let mut input = serde_json::Deserializer::from_str(content);
        match ProfileFields(Scope::Evidence, &mut false)
            .deserialize(&mut input)
            .and_then(|()| input.end())
        {
            Ok(()) => Ok(()),
            Err(error) if (error.is_syntax() || error.is_eof()) && !contains_secret(content) => {
                Ok(())
            }
            Err(_) => anyhow::bail!("unsafe profile evidence"),
        }
    }

    /// Older caches can retain a signed extension with duplicate keys, but
    /// editing it via a map would silently discard part of the signed value.
    pub(crate) fn ensure_editable(&self) -> Result<()> {
        ensure!(!self.labels.duplicate_fields, "ambiguous profile fields");
        Ok(())
    }

    pub fn parse(account: AccountId, json: &str) -> Result<Self> {
        let evidence = Evidence::parse(account, json)?;
        let event = evidence.event();
        ensure!(event.kind == Kind::Metadata, "expected kind 0 profile");
        super::seconds(event.created_at).context("invalid profile timestamp")?;
        Self::check_tags(&evidence)?;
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
    pub(crate) fn preferred_name(&self) -> Option<&Alias> {
        [self.labels.display_name.as_ref(), self.labels.name.as_ref()]
            .into_iter()
            .flatten()
            .find(|label| can_display_publicly(label))
    }

    pub(crate) fn ensure_presentable(&self) -> Result<()> {
        ensure!(
            [self.labels.display_name.as_ref(), self.labels.name.as_ref()]
                .into_iter()
                .flatten()
                .all(can_display_publicly),
            "invalid public profile label"
        );
        Ok(())
    }
    pub fn json(&self) -> &str {
        &self.json
    }
}
