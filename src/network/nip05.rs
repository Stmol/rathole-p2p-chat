//! NIP-05 domain evidence. A successful response proves only the domain's
//! claim. The caller must also check the account's signed profile.
//!
//! Resolve the absolute name once, reject the entire answer on any special
//! address and pin the checked set for the single request. Keep the original
//! hostname for TLS and HTTP. Never follow hints, redirects or proxy settings.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use nostr::key::PublicKey;
use rustls::RootCertStore;
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, Visitor},
};
use tokio::{net::lookup_host, time::timeout};
use url::Host;

use crate::domain::identity::AccountId;

#[cfg(test)]
mod tests;

const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const DEADLINE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Identifier(String);

impl Identifier {
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let (local, domain) = text
            .split_once('@')
            .context("NIP-05 requires name@domain")?;
        ensure!(
            local.len() <= 64
                && local.split('.').all(|part| !part.is_empty()
                    && part.bytes().all(|byte| byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'_' | b'-'))),
            "invalid NIP-05 local name"
        );
        ensure!(
            domain.len() <= 253
                && domain.contains('.')
                && domain
                    .split('.')
                    .all(|label| (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label.bytes().all(|byte| byte.is_ascii_lowercase()
                            || byte.is_ascii_digit()
                            || byte == b'-'))
                && matches!(Host::parse(domain), Ok(Host::Domain(parsed)) if parsed == domain)
                && ![".localhost", ".local", ".onion", ".home.arpa"]
                    .iter()
                    .any(|suffix| domain.ends_with(suffix))
                && domain != "home.arpa",
            "invalid NIP-05 public domain"
        );
        Ok(Self(text.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn parts(&self) -> (&str, &str) {
        self.as_str()
            .split_once('@')
            .expect("validated NIP-05 identifier")
    }

    pub(crate) async fn resolve(&self) -> Result<AccountId> {
        timeout(DEADLINE, async {
            let (_, domain) = self.parts();
            let absolute = format!("{domain}.");
            let answers = lookup_host((absolute.as_str(), 443))
                .await
                .context("NIP-05 DNS lookup failed")?;
            self.fetch(Destination::public(answers)?).await
        })
        .await
        .context("NIP-05 lookup timed out")?
    }

    async fn fetch(&self, destination: Destination) -> Result<AccountId> {
        let (local, domain) = self.parts();
        let tls = super::tls_config(destination.roots)?;
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(domain, &destination.addresses)
            .build()
            .context("building NIP-05 HTTPS client")?;
        let mut response = client
            .get(format!(
                "https://{domain}/.well-known/nostr.json?name={local}"
            ))
            .send()
            .await
            .context("NIP-05 HTTPS request failed")?;
        ensure!(
            response.status() == reqwest::StatusCode::OK,
            "NIP-05 returned HTTP {}",
            response.status().as_u16()
        );
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.context("reading NIP-05 response")? {
            ensure!(
                chunk.len() <= MAX_RESPONSE_BYTES - body.len(),
                "NIP-05 response exceeds {MAX_RESPONSE_BYTES} bytes"
            );
            body.extend_from_slice(&chunk);
        }
        mapping(local, &body)
    }
}

struct Destination {
    addresses: Vec<SocketAddr>,
    roots: RootCertStore,
}

impl Destination {
    fn public(answers: impl Iterator<Item = SocketAddr>) -> Result<Self> {
        let addresses = answers.collect::<Vec<_>>();
        ensure!(!addresses.is_empty(), "NIP-05 DNS returned no addresses");
        for address in &addresses {
            ensure!(
                public_ip(address.ip()),
                "NIP-05 DNS returned non-public address {}",
                address.ip()
            );
        }
        Ok(Self {
            addresses,
            roots: super::trusted_roots(),
        })
    }
}

/// Conservatively exclude IANA special-purpose ranges (including exceptions
/// within them). IPv6 permits only global unicast, excluding transition and
/// documentation prefixes. IPv4-mapped IPv6 never reaches the connector.
fn public_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 31, 196, _]
                | [192, 52, 193, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [192, 175, 48, _]
                | [198, 18..=19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            let segments = ip.segments();
            (0x2000..=0x3fff).contains(&segments[0])
                && !matches!(
                    segments,
                    [0x2001, 0..=0x1ff | 0xdb8, ..]
                        | [0x2002, ..]
                        | [0x2620, 0x4f, 0x8000, ..]
                        | [0x3fff, 0..=0xfff, ..]
                )
        }
    }
}

#[derive(Deserialize)]
struct Document {
    #[serde(deserialize_with = "unique_names")]
    names: HashMap<String, String>,
}

fn mapping(local: &str, body: &[u8]) -> Result<AccountId> {
    // Serde also accepts structs as positional arrays, which NIP-05 does not.
    ensure!(
        body.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{'),
        "expected NIP-05 JSON object"
    );
    let document: Document = serde_json::from_slice(body).map_err(|error| {
        anyhow::anyhow!(
            "invalid or ambiguous NIP-05 document at line {}, column {}",
            error.line(),
            error.column()
        )
    })?;
    let hex = document
        .names
        .get(local)
        .context("NIP-05 exact name missing")?;
    let key =
        PublicKey::from_hex(hex).map_err(|_| anyhow::anyhow!("invalid NIP-05 hexadecimal key"))?;
    let account = AccountId::from_public_key(key)?;
    ensure!(account.hex() == *hex, "NIP-05 key must be lowercase hex");
    Ok(account)
}

fn unique_names<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<HashMap<String, String>, D::Error> {
    struct Names;
    impl<'de> Visitor<'de> for Names {
        type Value = HashMap<String, String>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a NIP-05 names object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut names = HashMap::new();
            while let Some((name, key)) = entries.next_entry()? {
                if names.insert(name, key).is_some() {
                    return Err(A::Error::custom("duplicate NIP-05 name"));
                }
            }
            Ok(names)
        }
    }
    deserializer.deserialize_map(Names)
}
