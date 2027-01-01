//! Policy explanations shared by relay details and the action menu.

use crate::{network::chat::IrohPathMode, tui::model::TransportMode};

pub(super) const HOME_RELAYS: &str = "Enabled rows are home relay choices for this device. It may still contact a disabled relay if it is a peer's home relay.";
pub(super) const DIRECT_LIMITS: &str =
    "Direct only disables chat relays. Traffic can go beyond the LAN.";
pub(super) const BLOCKED: &str = "Saved mode unknown\nEdits blocked\nRecover and restart";

/// Keep the announcement warning visible while the user moves between modes.
/// A temporary selection can mask an already saved direct-only default.
pub(super) fn mode_notice(mode: TransportMode) -> String {
    let restart = match mode {
        TransportMode::Saved(_) => "If saved, this repeats on restart.",
        TransportMode::Temporary {
            saved: IrohPathMode::DirectOnly,
            ..
        } => "Saved mode repeats this on restart.",
        TransportMode::Temporary { .. } => "No announcement on normal restart.",
        TransportMode::Blocked(_) => unreachable!("blocked settings cannot open the relay menu"),
    };
    format!(
        "{DIRECT_LIMITS} LAN multicast shares your public peer ID, local addresses and UDP port. {restart}"
    )
}
