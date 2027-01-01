//! Complete v2 TOML adds independent network.nostr policy. Only v1
//! lacks that table and acquires the shipped preferences during upgrade.
//! The v2 legacy reader accepts only the version and those two Iroh fields.
//! Saving rewrites the document in declaration order, dropping comments and
//! custom formatting. Unchanged settings and rollback preserve exact bytes.

use std::{collections::HashSet, path::Path};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    domain::{
        nostr::{MAX_RELAYS, NostrEdit, NostrPolicy, NostrRow},
        relay::{BUILT_IN_RELAY_SET_VERSION, IrohEdit, RelayServer, RelaySource, built_in_relays},
    },
    network::chat::{IrohPathMode, parse_public_relay_url},
};

const VERSION: u8 = 2;
const LEGACY_VERSION: u8 = 2;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    network: Network,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Network {
    mode: String,
    iroh: Iroh,
    nostr: Option<Nostr>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Nostr {
    built_in_version: u8,
    relays: Vec<DiscoveryRow>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DiscoveryRow {
    url: String,
    source: RelaySource,
    search: bool,
    publish: bool,
}

impl Nostr {
    fn policy(self) -> Result<NostrPolicy> {
        let rows = self
            .relays
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                NostrRow::new(&row.url, row.source, row.search, row.publish)
                    .map_err(|error| anyhow!("invalid network.nostr.relays[{index}].url: {error}"))
            })
            .collect::<Result<_>>()?;
        NostrPolicy::new(self.built_in_version, rows)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Iroh {
    built_in_version: u8,
    relays: Vec<RelayServer>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    version: u8,
    built_in_version: u8,
    relays: Vec<RelayServer>,
}

/// Validated public policy. An empty set is structurally valid even if the
/// selected mode would require an enabled relay at bind time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Settings {
    mode: IrohPathMode,
    iroh: Iroh,
    pub(super) nostr: NostrPolicy,
}

impl Settings {
    fn validated(mode: IrohPathMode, iroh: Iroh, nostr: NostrPolicy) -> Result<Self> {
        let mut seen = HashSet::new();
        for (index, relay) in iroh.relays.iter().enumerate() {
            let url = parse_public_relay_url(&relay.url)
                .map_err(|error| anyhow!("unusable relays[{index}].url: {error}"))?;
            ensure!(seen.insert(url), "duplicate relays[{index}].url");
        }
        Ok(Self { mode, iroh, nostr })
    }

    pub(crate) fn nostr(&self) -> &NostrPolicy {
        &self.nostr
    }

    pub(crate) fn mode(&self) -> IrohPathMode {
        self.mode
    }

    pub(crate) fn relays(&self) -> &[RelayServer] {
        &self.iroh.relays
    }

    pub(crate) fn edit_iroh(&self, edit: IrohEdit) -> Result<Self> {
        let mut rows = self.relays().to_vec();
        match edit {
            IrohEdit::Add(url) => rows.push(RelayServer::new(url, RelaySource::User)),
            IrohEdit::Enable { index, enabled } => {
                rows.get_mut(index)
                    .context("Iroh row no longer configured")?
                    .enabled = enabled;
            }
            IrohEdit::Remove { index } => {
                let row = rows.get(index).context("Iroh row no longer configured")?;
                ensure!(
                    row.source == RelaySource::User,
                    "Cannot remove a built-in Iroh relay"
                );
                rows.remove(index);
            }
        }
        self.with_policy(self.mode, rows)
            .map_err(|error| anyhow!("Iroh: {error}"))
    }

    pub(crate) fn edit_nostr(&self, edit: NostrEdit) -> Result<NostrPolicy> {
        let mut rows = self.nostr.rows().to_vec();
        match edit {
            NostrEdit::Add(url) => rows.push(
                NostrRow::new(&url, RelaySource::User, false, false)
                    .map_err(|error| anyhow!("Nostr: {error}"))?,
            ),
            NostrEdit::Search { index, enabled } => {
                rows.get_mut(index)
                    .context("Nostr row no longer configured")?
                    .search = enabled;
            }
            NostrEdit::Publish { index, enabled } => {
                rows.get_mut(index)
                    .context("Nostr row no longer configured")?
                    .publish = enabled;
            }
            NostrEdit::Remove { index } => {
                let row = rows.get(index).context("Nostr row no longer configured")?;
                ensure!(
                    row.source == RelaySource::User,
                    "Cannot remove a built-in Nostr relay"
                );
                rows.remove(index);
            }
        }
        NostrPolicy::new(self.nostr.built_in_version, rows)
            .map_err(|error| anyhow!("Nostr: {error}"))
    }

    pub(crate) fn with_policy(&self, mode: IrohPathMode, relays: Vec<RelayServer>) -> Result<Self> {
        Self::validated(
            mode,
            Iroh {
                built_in_version: self.iroh.built_in_version,
                relays,
            },
            self.nostr.clone(),
        )
    }

    pub(super) fn shipped() -> Result<Self> {
        Self::validated(
            IrohPathMode::Auto,
            Iroh {
                built_in_version: BUILT_IN_RELAY_SET_VERSION,
                relays: built_in_relays(),
            },
            NostrPolicy::shipped(),
        )
    }

    pub(super) fn decode_versioned(path: &Path, bytes: &[u8]) -> Result<(u8, Self)> {
        let doc: Document = parse(path, bytes, Format::Config)?;
        let nostr = match (doc.version, doc.network.nostr) {
            (1, None) => NostrPolicy::shipped(),
            (VERSION, Some(policy)) => policy
                .policy()
                .map_err(|error| Format::Config.issue(path, error.to_string()))?,
            (1, Some(_)) => {
                return Err(Format::Config.issue(path, "unexpected network.nostr in version 1"));
            }
            (VERSION, None) => {
                return Err(Format::Config
                    .issue(path, format!("missing network.nostr in version {VERSION}")));
            }
            (version, _) => {
                return Err(Format::Config.issue(
                    path,
                    format!("unsupported version {version}, expected 1 or {VERSION}"),
                ));
            }
        };
        let mode = IrohPathMode::parse(&doc.network.mode).map_err(|_| {
            Format::Config.issue(
                path,
                "invalid network.mode. Use auto, relay-only or direct-only",
            )
        })?;
        Self::validated(mode, doc.network.iroh, nostr)
            .map(|policy| (doc.version, policy))
            .map_err(|error| Format::Config.issue(path, format!("network.iroh: {error}")))
    }

    pub(super) fn decode(path: &Path, bytes: &[u8]) -> Result<Self> {
        let (version, policy) = Self::decode_versioned(path, bytes)?;
        check_version(path, version, VERSION, Format::Config)?;
        Ok(policy)
    }

    pub(super) fn legacy(path: &Path, bytes: &[u8]) -> Result<Self> {
        let doc: Legacy = parse(path, bytes, Format::Legacy)?;
        check_version(path, doc.version, LEGACY_VERSION, Format::Legacy)?;
        Self::validated(
            IrohPathMode::Auto,
            Iroh {
                built_in_version: doc.built_in_version,
                relays: doc.relays,
            },
            NostrPolicy::shipped(),
        )
        .map_err(|error| Format::Legacy.issue(path, error.to_string()))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        Ok(toml::to_string_pretty(&Document {
            version: VERSION,
            network: Network {
                mode: self.mode.as_str().to_owned(),
                iroh: self.iroh.clone(),
                nostr: Some(Nostr {
                    built_in_version: self.nostr.built_in_version,
                    relays: self
                        .nostr
                        .rows()
                        .iter()
                        .map(|row| DiscoveryRow {
                            url: row.relay().as_str().to_owned(),
                            source: row.source,
                            search: row.search,
                            publish: row.publish,
                        })
                        .collect(),
                }),
            },
        })?
        .into_bytes())
    }
}

fn check_version(path: &Path, actual: u8, supported: u8, format: Format) -> Result<()> {
    ensure!(
        actual == supported,
        format.issue(
            path,
            format!("unsupported version {actual}, expected {supported}")
        )
    );
    Ok(())
}

#[derive(Clone, Copy)]
enum Format {
    Config,
    Legacy,
}

impl Format {
    fn issue(self, path: &Path, reason: impl Into<String>) -> anyhow::Error {
        super::DocumentIssue {
            path: path.to_owned(),
            document: match self {
                Self::Config => "config.toml",
                Self::Legacy => "relays.toml",
            },
            reason: reason.into(),
        }
        .into()
    }
}

fn parse<T: DeserializeOwned>(path: &Path, bytes: &[u8], format: Format) -> Result<T> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        format.issue(
            path,
            format!("invalid UTF-8 at byte {}", error.valid_up_to()),
        )
    })?;
    // TOML diagnostics include rejected keys and the original source line.
    let diagnostic = |error: toml::de::Error| {
        format.issue(
            path,
            format!("invalid TOML or schema (byte range {:?})", error.span()),
        )
    };
    let document = toml::de::DeTable::parse(text).map_err(diagnostic)?;
    // Serde also accepts positional arrays for structs and single-key
    // tables for unit enums. Require the documented TOML shapes first.
    let root = document.get_ref();
    let tables = match format {
        Format::Legacy => vec![("legacy", root)],
        Format::Config => {
            let network = root
                .get("network")
                .and_then(|value| value.get_ref().as_table())
                .ok_or_else(|| format.issue(path, "expected a network table"))?;
            let iroh = network
                .get("iroh")
                .and_then(|value| value.get_ref().as_table())
                .ok_or_else(|| format.issue(path, "expected a network.iroh table"))?;
            let mut tables = vec![("network.iroh", iroh)];
            if let Some(value) = network.get("nostr") {
                let nostr = value
                    .get_ref()
                    .as_table()
                    .ok_or_else(|| format.issue(path, "expected a network.nostr table"))?;
                tables.push(("network.nostr", nostr));
            }
            tables
        }
    };
    for (field, table) in tables {
        if let Some(rows) = table
            .get("relays")
            .and_then(|value| value.get_ref().as_array())
        {
            ensure!(
                field != "network.nostr" || rows.len() <= MAX_RELAYS,
                format.issue(
                    path,
                    format!("network.nostr.relays exceeds {MAX_RELAYS} rows")
                )
            );
            for (index, row) in rows.iter().enumerate() {
                ensure!(
                    row.get_ref()
                        .get("source")
                        .is_some_and(|source| source.get_ref().as_str().is_some()),
                    format.issue(path,format!("expected a row with string {field}.relays[{index}].source (byte range {:?})",
                    row.span()
                    ))
                );
            }
        }
    }
    T::deserialize(toml::Deserializer::from(document)).map_err(diagnostic)
}
