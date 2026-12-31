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
    /// Manage the local one-way contact list.
    Contacts,
    /// Inspect and manage relay configuration.
    Relays,
    /// Create, restore, and inspect the local identity.
    Identity,
}

#[derive(Debug, Subcommand)]
pub enum InviteCommand {
    /// Print a new signed invitation for this device.
    Create,
    /// Verify a signed invitation from stdin without changing contacts.
    Inspect,
    /// Approve an invitation from stdin after independent account confirmation.
    Accept {
        /// Full canonical npub confirmed through a trusted channel.
        expected_npub: String,
    },
}
