# Design

## Context

The existing event already binds account and endpoint consent and separates import freshness from durable permission. Its devices array currently admits one item. The application opens one session per PeerId and the TUI keys drafts by endpoint. Extend these paths in place.

## Goals / Non-Goals

Support several concurrently reachable devices with one owner signer. Require independent confirmation of the owner npub and the new peer ID. Preserve isolated device conversations, local one-way grants, online delivery and CBOR v1. Exclude root-key transfer, owner rotation, automatic distribution, cross-device chat history and receipt fan-out.

## Decisions

### Requests and roster

- The secondary runs `devices request <owner-npub>` and shares one bounded canonical JSON request with version, owner npub and the existing signed device-consent object. Print the peer ID separately on stderr for independent comparison. No account secret leaves either installation. The request reserves no permission.
- `devices approve <expected-peer>` reads that request on stdin. Require strict account, endpoint, purpose, signature, canonical encoding and size checks. Both approval and `devices revoke <peer>` durably replace the verified owner roster before returning its signed event. `devices list` shows the locally known primary, secondaries and withdrawals. A profile without an issued roster has its primary alone.
- Keep the existing event kind, d tag, revision, seven-day import window, 16 KiB event bound and device proof. The first entry is the immutable primary. Sort secondaries and a trailing optional `revoked` array of peer IDs independently. Omit an empty withdrawal list to preserve existing single-device bytes. Require 1–8 active devices, with at most 64 total secondary identities including withdrawals. Reject duplicates, overlap, primary withdrawal and resurrection. Reserve capacity to withdraw any active secondary.
- Reject stale revisions and same-revision conflicts. A successor must retain the primary and every prior withdrawal, accounting for each removed active endpoint in the withdrawal list. Reissue preserves all evidence. If a mutation falls in the same second as issuance, allow at most one second for the next timestamp, then fail visibly if the clock has not advanced. Never issue in the future.
- Revocation is permanent for that peer ID. A new endpoint needs a new request. An intercepted request cannot independently grant permission. Consent reflects the signed association, not current presence. A signed withdrawal list also reveals former devices to recipients. Disclose that privacy cost.

### Local identity and authority

- Keep the owner marker as a bare canonical npub. Before returning a request, atomically pin the signed request in account.npub with a pending-v1 prefix. Pending profiles cannot bootstrap an ordinary identity, chat, change contacts or issue rosters. Permit a matching request retry or link using only the actual device credential. If refused, abandon that installation and start with a different device identity. Resetting the marker could reuse an already approved peer. The explicit `devices link <owner-npub>` command atomically installs a versioned linked marker containing the public signed roster. Older binaries reject both markers.
- Require an existing local credential, valid signed authorisation of the exact local endpoint as a secondary, fresh import window and matching expected owner. A clean profile has no owner roster, signed contact history or ordinary contacts. Check this before issuing a request and before the role switch. Never implicitly migrate grants or switch an already linked profile to another owner. Explicit linking retains any prior local secret in its original store but confers no authority over the linked account.
- Recheck the marker, event and actual local device on each bootstrap. Represent owner signing and linked evidence as distinct alternatives. Never load a signer for a linked account. Block automatic bootstrap without account.npub if either friends.json or roster.json remains. Preserve first-use upgrades with ordinary v1 contacts. Hold the profile lock for mutations and the identity lock for marker transitions.
- On a linked installation `account` and the TUI show the owner's npub with the local peer ID. A secondary may locally approve friends. It cannot issue or change a roster. Linking a fresh update for the same owner requires a valid successor still authorising that secondary. Withdrawal enforcement is local to friends accepting a newer roster, independent of cooperation from the removed device.

### Friend permissions and presentation

- Extend friends.json to v2 with per-device local selections. Preserve reading of canonical v1 approvals and tombstones. Write v2 on the next change. Keep contacts.toml v1 separate. Bound records and active approved endpoints to 256 each and keep the existing document byte limit.
- Apply `invite accept <npub>` as an explicit approval of the complete newer roster, including previously locally removed endpoints still authorised by that roster. Identical replay cannot restore a local removal. Reject overlapping grants and preserve the highest revision after removal. Keep each active endpoint separately selectable and labelled by verified account and distinct peer ID. Removing one affects that device alone.
- Show all devices and warn in inspection and acceptance that a newer roster approves every listed active endpoint, including locally removed ones. Scope tombstones to the signing account because a claimed withdrawal alone cannot prove historical control of a third party's endpoint.
- The owner sends updated rosters privately to each friend. Each friend closes the TUI and accepts the update before starting chat. No live session can keep an obsolete in-process snapshot across an offline edit. All clients use the same effective permission repository.

## Risks / Trade-offs

- A friend without a recent update may still grant access → report the local nature of withdrawals and manual delivery.
- A signed event can be forwarded → disclose that it links account, active and withdrawn device identifiers.
- Deleting or rolling back roster.json loses the owner's record of withdrawals → older requests could be approved again on that installation. Friends retaining newer state still reject rollback. Reject missing account markers with residual signed state.
- Each endpoint consumes resources → bound roster, approved endpoints and input size before allocation and network activity.

## Migration Plan

Read owner pins, single-device signed events and v1 friends unchanged. Preserve device-only contacts in their current file. Older clients cannot interpret linked markers, extended rosters or v2 approvals. Avoid rolling back an enrolled profile because stale contact snapshots may restore withdrawn access.
