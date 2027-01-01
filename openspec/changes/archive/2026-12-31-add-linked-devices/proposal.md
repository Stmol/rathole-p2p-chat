# Proposal

## Why

A single approved endpoint prevents using the same account on a second installation without sharing its signing secret. Users need an offline way to enrol another device and withdraw its permissions at contacts that receive an update.

## What Changes

- Add `rathole devices request <owner-npub>`, `approve <expected-peer>`, `link <owner-npub>`, `list` and `revoke <peer>`. Transfer only public signed documents.
- Let a clean secondary profile explicitly adopt a verified owner identity. Display that account across restarts without granting account signing authority.
- Let contacts approve the full signed roster through the existing invite flow. Show one individually addressable chat per approved endpoint. Keep each send bound to one device.
- Preserve owner pins, single-device invitations and contacts.toml v1. Reject missing account markers when recorded rosters or approved contact history remain. Do not change CBOR, publish data, synchronise messages or imply instant remote revocation.

## Capabilities

### New Capabilities

- `linked-devices`: account-owner control of enrolment and withdrawal, linked profile identity and restrictions.

### Modified Capabilities

- `nostr-account`: linked profiles use the signed owner identity and retain device credentials only for transport. Residual account state prevents automatic marker recreation.
- `verified-invitations`: authenticated rosters, explicit updates, per-device permission and selection.

## Impact

CLI, profile bootstrap, signed-event codec, public account marker, owner roster, approved contacts, TUI and documentation. Old clients cannot read linked markers or multi-device state. Revocations reach each friend only when they accept a newer signed roster.
