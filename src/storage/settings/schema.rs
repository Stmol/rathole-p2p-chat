//! Complete v1 TOML: version, network.mode and network.iroh with a
//! built_in_version byte and an ordered array of url/source/enabled rows.
//! The v2 legacy reader accepts only the version and those two Iroh fields.
//! Saving rewrites the document in declaration order, dropping comments and
//! custom formatting. Unchanged settings and rollback preserve exact bytes.

use std::{collections::HashSet, path::Path};

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    domain::relay::{BUILT_IN_RELAY_SET_VERSION, RelayServer, built_in_relays},
    network::chat::{IrohPathMode, parse_public_relay_url},
};

const VERSION: u8 = 1;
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
}

impl Settings {
    fn validated(mode: IrohPathMode, iroh: Iroh) -> Result<Self> {
        let mut seen = HashSet::new();
        for (index, relay) in iroh.relays.iter().enumerate() {
            let url = parse_public_relay_url(&relay.url)
                .map_err(|error| anyhow!("unusable relays[{index}].url: {error}"))?;
            ensure!(seen.insert(url), "duplicate relays[{index}].url");
        }
        Ok(Self { mode, iroh })
    }

    pub(crate) fn mode(&self) -> IrohPathMode {
        self.mode
    }

    pub(crate) fn relays(&self) -> &[RelayServer] {
        &self.iroh.relays
    }

    pub(crate) fn with_policy(&self, mode: IrohPathMode, relays: Vec<RelayServer>) -> Result<Self> {
        Self::validated(
            mode,
            Iroh {
                built_in_version: self.iroh.built_in_version,
                relays,
            },
        )
    }

    pub(super) fn shipped() -> Result<Self> {
        Self::validated(
            IrohPathMode::Auto,
            Iroh {
                built_in_version: BUILT_IN_RELAY_SET_VERSION,
                relays: built_in_relays(),
            },
        )
    }

    pub(super) fn decode(path: &Path, bytes: &[u8]) -> Result<Self> {
        let doc: Document = parse(path, bytes, VERSION)?;
        check_version(path, doc.version, VERSION)?;
        let mode = IrohPathMode::parse(&doc.network.mode)
            .map_err(|_| anyhow!("invalid network.mode in {path:?}"))?;
        Self::validated(mode, doc.network.iroh)
            .map_err(|error| anyhow!("invalid settings in {path:?}: {error}"))
    }

    pub(super) fn legacy(path: &Path, bytes: &[u8]) -> Result<Self> {
        let doc: Legacy = parse(path, bytes, LEGACY_VERSION)?;
        check_version(path, doc.version, LEGACY_VERSION)?;
        Self::validated(
            IrohPathMode::Auto,
            Iroh {
                built_in_version: doc.built_in_version,
                relays: doc.relays,
            },
        )
        .map_err(|error| anyhow!("invalid legacy settings in {path:?}: {error}"))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        Ok(toml::to_string_pretty(&Document {
            version: VERSION,
            network: Network {
                mode: self.mode.as_str().to_owned(),
                iroh: self.iroh.clone(),
            },
        })?
        .into_bytes())
    }
}

fn check_version(path: &Path, actual: u8, supported: u8) -> Result<()> {
    ensure!(
        actual == supported,
        "unsupported version {actual} in {path:?}, expected {supported}"
    );
    Ok(())
}

fn parse<T: DeserializeOwned>(path: &Path, bytes: &[u8], version: u8) -> Result<T> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| anyhow!("invalid UTF-8 in {path:?} at byte {}", error.valid_up_to()))?;
    // TOML diagnostics include rejected keys and the original source line.
    let diagnostic = |error: toml::de::Error| {
        anyhow!(
            "invalid TOML or schema in {path:?} (expected version {version}, byte range {:?})",
            error.span()
        )
    };
    let document = toml::de::DeTable::parse(text).map_err(diagnostic)?;
    // Serde also accepts positional arrays for structs and single-key
    // tables for unit enums. Require the documented TOML shapes first.
    let mut table = document.get_ref();
    if version == VERSION {
        for field in ["network", "iroh"] {
            table = table
                .get(field)
                .and_then(|value| value.get_ref().as_table())
                .ok_or_else(|| {
                    anyhow!("expected a {field} table in {path:?} (version {version})")
                })?;
        }
    }
    if let Some(rows) = table
        .get("relays")
        .and_then(|value| value.get_ref().as_array())
    {
        for (index, row) in rows.iter().enumerate() {
            ensure!(
                row.get_ref()
                    .get("source")
                    .is_some_and(|source| source.get_ref().as_str().is_some()),
                "expected a row with string relays[{index}].source in {path:?} (byte range {:?})",
                row.span()
            );
        }
    }
    T::deserialize(toml::Deserializer::from(document)).map_err(diagnostic)
}
