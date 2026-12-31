//! Explicit Nostr operations. Lookup never opens a local profile. Publishing
//! holds the same exclusive lock as offline roster issuance through relay OK.

use std::io::Write;

use anyhow::{Context, Result, ensure};
use nostr::{
    event::{EventBuilder, FinalizeEvent, Kind},
    types::Timestamp,
};

use super::{exclusive_identity, invitations};
use crate::{
    cli::DiscoverCommand,
    domain::identity::AccountId,
    invitation::{Change, VerifiedInvitation},
    network::{
        discovery::{Profile, Relay},
        nip05::Identifier,
    },
    storage::{account::Identity, sqlite::Repository},
};

#[cfg(test)]
mod tests;

struct Mapping {
    name: Identifier,
    account: AccountId,
}

impl Mapping {
    async fn resolve(text: &str) -> Result<Self> {
        let name = Identifier::parse(text)?;
        let account = name.resolve().await?;
        Ok(Self { name, account })
    }

    async fn profile(&self, relay: &Relay) -> Result<Profile> {
        relay.profile(self.account, self.name.as_str()).await
    }
}

pub(super) async fn run(command: DiscoverCommand) -> Result<()> {
    match command {
        DiscoverCommand::Publish { relay, nip05 } => {
            let relay = Relay::parse(&relay)?;
            let (_lock, repository, identity) = exclusive_identity()?;
            identity.authority.signer()?;
            let mapping = match nip05 {
                Some(name) => Some(Mapping::resolve(&name).await?),
                None => None,
            };
            let receipt = publish(&relay, repository, identity, mapping).await?;
            receipt.report(std::io::stdout().lock())
        }
        DiscoverCommand::Lookup { identifier, relay } => {
            let relay = Relay::parse(&relay)?;
            invitations::inspect(
                Target::resolve(&identifier)
                    .await?
                    .lookup(&relay, None)
                    .await?,
            )
        }
        DiscoverCommand::Add {
            identifier,
            expected_npub,
            relay,
        } => {
            let relay = Relay::parse(&relay)?;
            let expected = AccountId::parse_npub(&expected_npub)?;
            let target = Target::resolve(&identifier).await?;
            invitations::accept(target.lookup(&relay, Some(expected)).await?, expected)
        }
    }
}

enum Target {
    Key(AccountId),
    Name(Mapping),
}

impl Target {
    async fn resolve(identifier: &str) -> Result<Self> {
        if identifier.contains('@') {
            Ok(Self::Name(Mapping::resolve(identifier).await?))
        } else {
            Ok(Self::Key(AccountId::parse_npub(identifier)?))
        }
    }

    async fn lookup(
        self,
        relay: &Relay,
        expected: Option<AccountId>,
    ) -> Result<VerifiedInvitation> {
        let account = match &self {
            Self::Key(key) => *key,
            Self::Name(mapping) => mapping.account,
        };
        if let Some(expected) = expected {
            ensure!(
                account == expected,
                "discovery key does not match expected npub"
            );
        }
        if let Self::Name(mapping) = self {
            ensure!(
                matches!(mapping.profile(relay).await?, Profile::Matching),
                "missing signed NIP-05 profile on the selected relay"
            );
        }
        relay.roster(account).await
    }
}

#[derive(Debug)]
struct Receipt(String);

impl Receipt {
    fn report(self, mut output: impl Write) -> Result<()> {
        writeln!(output, "{}", self.0)
            .and_then(|()| output.flush())
            .with_context(|| format!("{} (could not write confirmation)", self.0))
    }
}

async fn publish(
    relay: &Relay,
    repository: Repository,
    identity: Identity,
    mapping: Option<Mapping>,
) -> Result<Receipt> {
    let signer = identity.authority.signer()?;
    let metadata = if let Some(mapping) = mapping {
        ensure!(
            mapping.account == identity.account_id,
            "domain mapping does not match local account"
        );
        match mapping.profile(relay).await? {
            Profile::Matching => None,
            Profile::Missing => {
                writeln!(
                    std::io::stderr().lock(),
                    "Publishing a new name profile can replace metadata unseen by this relay."
                )?;
                let content = serde_json::json!({"nip05": mapping.name.as_str()});
                Some(EventBuilder::new(Kind::Metadata, content.to_string()).finalize(signer)?)
            }
        }
    } else {
        None
    };
    writeln!(
        std::io::stderr().lock(),
        "Publishing {} exposes all active and withdrawn device IDs publicly.",
        identity.account_id.npub()
    )?;
    let roster = invitations::issue(repository, identity, Change::Renew, Timestamp::now())?;
    let mut receipt = String::new();
    if let Some(metadata) = metadata {
        relay
            .publish(&metadata)
            .await
            .context("name profile publication unconfirmed, roster not sent")?;
        receipt = format!("Relay acknowledged name profile {}\n", metadata.id.to_hex());
    }
    relay
        .publish(roster.event())
        .await
        .with_context(|| format!("{receipt}roster publication unconfirmed"))?;
    Ok(Receipt(format!(
        "{receipt}Relay acknowledged roster {} for {}",
        roster.event_id(),
        roster.account().npub()
    )))
}
