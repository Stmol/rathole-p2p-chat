//! Read-only publication documents. Only a device list has an import window.
use super::PUBLISH_PROFILE;
use crate::{
    domain::account_profile::{
        Kind, ProfileView, PublicationPreview, PublicationTargets, RelayStatus, Renewal, Retry,
    },
    tui::components::form::{Document, date},
};
use ratatui::style::Style;

pub(super) const RECEIPTS: &str =
    "Receipts cannot guarantee indexing,\nreplication or chat reachability.";

pub(super) fn routes(doc: &mut Document, normal: Style, muted: Style) {
    doc.push(
        "Relays → Nostr · Add a relay if needed\nand enable Publish for that relay.",
        muted,
    );
    doc.push(
        "Public name · Choose a relay that\naccepts and indexes public profiles.",
        normal,
    );
    doc.push(
        "Device list · Separately pick a relay\nfriends can query by key.",
        normal,
    );
}

pub(super) fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Metadata => "Public name",
        Kind::Roster => "Device list",
    }
}

pub(super) fn review(
    doc: &mut Document,
    preview: &PublicationPreview,
    normal: Style,
    warning: Style,
) {
    doc.push(&preview.npub, normal);
    doc.push(
        "Others can keep copies even after you stop publishing.",
        warning,
    );
    if let Some(profile) = &preview.metadata {
        doc.push(label(Kind::Metadata), normal.bold());
        doc.push("Replaces the entire signed profile.", warning);
        if let Some(previous) = &profile.previous_display_name {
            doc.push(&format!("Previous display_name · {previous:?}"), normal);
        }
        doc.push(
            &format!("display_name · {:?}", profile.display_name),
            normal,
        );
        if let Some(handle) = &profile.name {
            doc.push(&format!("name · {handle:?}"), normal);
        }
        if !profile.preserved.is_empty() {
            doc.push(&format!("Preserved · {}", profile.preserved), normal);
        }
        if !profile.incomplete.is_empty() {
            doc.push(
                "Incomplete checks. These sources could hold newer data.",
                warning,
            );
            for relay in &profile.incomplete {
                doc.push(relay.as_str(), warning);
            }
        }
        let (_, targets) = preview.choice.name.as_ref().expect("reviewed name");
        destinations(doc, targets, normal, warning);
    }
    if let Some(devices) = &preview.devices {
        doc.push(label(Kind::Roster), normal.bold());
        doc.push(
            "Links active and withdrawn device IDs to this account.",
            warning,
        );
        doc.push(
            &format!(
                "Active {} · Withdrawn {}",
                devices.active, devices.withdrawn
            ),
            normal,
        );
        doc.push(&format!("Revision {}", devices.revision), normal);
        doc.push(&format!("Expires {}", date(devices.expires_at)), normal);
        let targets = preview.choice.devices.as_ref().expect("reviewed devices");
        destinations(doc, targets, normal, warning);
    }
}

fn destinations(doc: &mut Document, targets: &PublicationTargets, normal: Style, warning: Style) {
    doc.push("Send to", normal.bold());
    for relay in &targets.relays {
        doc.push(relay.as_str(), normal);
    }
    let retry = match targets.retry {
        Retry::Once => "One attempt per relay. No retries.",
        Retry::RetryTransient => {
            "Up to two transient retries after 5 and 30 seconds, including across restart."
        }
    };
    doc.push(retry, warning);
}

pub(super) fn summary(doc: &mut Document, view: &ProfileView, warning: Style, muted: Style) {
    for kind in &view.failed_stops {
        doc.push(
            &format!(
                "{} paused. Stop not saved. Retry Stop before restarting or sends may resume.",
                label(*kind)
            ),
            warning,
        );
    }
    if view.metadata.is_none() && view.publication.is_none() {
        if view.publication_pause.is_none() {
            doc.push("Publication · Off", muted);
        }
        return;
    }
    if let Some(status) = &view.metadata {
        doc.push(
            &format!("{} · {:?}", label(Kind::Metadata), status.coverage),
            warning,
        );
        if let Some(name) = &status.display_name {
            doc.push(&format!("display_name · {name:?}"), muted);
        }
    } else {
        doc.push("Public name · Off", muted);
    }
    if let Some(status) = &view.publication {
        let renewal = match status.renewal {
            Renewal::ClockBehind => "Paused. Correct the system clock and restart.",
            Renewal::Current => "Current",
            Renewal::Due => "Renewal due",
            Renewal::Expired => "Expired",
        };
        doc.push(
            &format!(
                "{} · {:?} · {renewal}",
                label(Kind::Roster),
                status.coverage
            ),
            warning,
        );
        if matches!(status.renewal, Renewal::Due | Renewal::Expired)
            && view.publication_pause.is_none()
            && !view.failed_stops.contains(&Kind::Roster)
        {
            doc.push(&format!("Renew via {PUBLISH_PROFILE}."), muted);
        }
    } else {
        doc.push("Device list · Off", muted);
    }
}

pub(super) fn details(doc: &mut Document, view: &ProfileView, normal: Style, muted: Style) {
    if view.metadata.is_none() && view.publication.is_none() {
        return;
    }
    let paused = view.publication_pause.is_some();
    doc.push(RECEIPTS, muted);
    doc.push("Closing Profile keeps approvals.", muted);
    if let Some(status) = &view.metadata {
        doc.push(label(Kind::Metadata), normal.bold());
        status_rows(doc, &status.targets, paused, normal, muted);
    }
    if let Some(status) = &view.publication {
        doc.push(label(Kind::Roster), normal.bold());
        doc.push(&format!("Expires {}", date(status.expires_at)), normal);
        status_rows(doc, &status.targets, paused, normal, muted);
    }
}

fn status_rows(
    doc: &mut Document,
    targets: &[RelayStatus],
    paused: bool,
    normal: Style,
    muted: Style,
) {
    for row in targets {
        doc.push(row.relay.as_str(), normal.bold());
        doc.push(
            &format!(
                "{:?} · Attempts {}{}",
                row.outcome,
                row.attempts,
                if row.enabled { "" } else { " · disabled" }
            ),
            normal,
        );
        if let Some(due) = row.due.filter(|_| !paused) {
            doc.push(
                &format!(
                    "Next {} {}",
                    if row.attempts == 0 {
                        "attempt"
                    } else {
                        "retry"
                    },
                    date(due.as_secs())
                ),
                muted,
            );
        }
    }
}
