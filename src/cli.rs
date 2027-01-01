//! Command-line definitions for the Rathole binary.
//!
//! Parsing selects an operation and captures its arguments. The application
//! validates account inputs before opening a profile or granting access.

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "rathole",
    version,
    about = "A decentralised communication foundation"
)]
/// Parsed command-line options for the Rathole binary.
pub struct Cli {
    #[command(subcommand)]
    /// Optional operation; no subcommand launches the TUI.
    pub command: Option<Command>,
}

/// Top-level Rathole operations exposed by the CLI.
///
/// The subcommands describe the product surface even while some operations
/// still direct the user to the TUI instead of executing a separate workflow.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Initialise the local Nostr account if needed and print its public npub offline.
    Account,
    /// Exchange signed device invitations offline.
    #[command(subcommand)]
    Invite(InviteCommand),
    /// Authorise and withdraw devices without sharing account secrets.
    #[command(subcommand)]
    Devices(DeviceCommand),
    /// Publish or find signed rosters on one explicitly selected Nostr relay.
    #[command(subcommand)]
    Discover(DiscoverCommand),
    /// Manage the local one-way contact list.
    Contacts,
    /// Inspect and manage relay configuration.
    Relays,
    /// Create, restore, and inspect the local identity.
    Identity,
}

#[derive(Debug, Subcommand)]
pub enum InviteCommand {
    /// Print a signed invitation for all authorised devices.
    Create,
    /// Verify a signed invitation from stdin without changing contacts.
    Inspect,
    /// Approve all listed devices, including locally removed ones on a newer roster.
    Accept {
        /// Full canonical npub confirmed through a trusted channel.
        expected_npub: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum DeviceCommand {
    /// Reserve this clean profile for one owner and print consent. Chat stays locked until linked.
    Request { owner_npub: String },
    /// Verify a request from stdin and authorise the independently checked peer.
    Approve { expected_peer: String },
    /// Adopt the confirmed owner's signed roster from stdin on the requesting device.
    Link { owner_npub: String },
    /// Show the locally known roster.
    List,
    /// Withdraw a secondary endpoint and print the updated roster for distribution.
    Revoke { peer: String },
}

#[derive(Debug, Subcommand)]
pub enum DiscoverCommand {
    /// Publicly expose the account and all active and withdrawn device IDs.
    Publish {
        /// WSS relay URL. Plain WS is restricted to loopback IPs.
        #[arg(long)]
        relay: String,
        /// Verify a hosted name and publish minimal metadata if the relay has no profile.
        #[arg(long)]
        nip05: Option<String>,
    },
    /// Verify a public npub or user@domain without granting access.
    Lookup {
        identifier: String,
        #[arg(long)]
        relay: String,
    },
    /// Approve the whole verified roster, including previously removed active devices.
    Add {
        identifier: String,
        /// Full npub confirmed independently with the owner.
        expected_npub: String,
        #[arg(long)]
        relay: String,
    },
}
