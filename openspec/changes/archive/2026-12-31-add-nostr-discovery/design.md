# Design

## Context

The owner already signs a seven-day addressable event of kind 32187 with the sole d tag `rathole/devices/v1`. Its canonical content binds the entire roster and each active device's consent. The repository checks revisions and local grants under the exclusive profile lock. Nostr discovery needs neither a new roster format nor changes to Iroh routing.

## Goals / Non-Goals

Support deliberate single-relay publication, read-only lookup and explicit one-way grants. Keep startup offline with respect to Nostr. Exclude address-book upload, name registration, automatic refresh, relay pools, authentication challenges, profile editing and guaranteed removal from public caches.

## Decisions

### Selected relay

Use [NIP-01](https://github.com/nostr-protocol/nips/blob/master/01.md) over tokio-tungstenite with Rustls and certificate verification. A single short-lived connection avoids background subscriptions and unintended relay discovery. Require an explicit WSS URL, or WS with a literal loopback IP. Reject credentials, fragments and redirects. Never use Iroh relays, published hints or a default endpoint. Use bounded messages and frames (64 KiB), at most 64 inbound messages per exchange and a finite deadline including connection and reads. Do not display untrusted relay diagnostics or secrets.

Send REQ with exact author, kind and roster d filter where applicable. Require the matching subscription and EOSE. Verify each event ID, author, signature, kind, timestamps and scope before selection. Deduplicate identical event IDs, reject conflicting revisions and validate roster succession in revision order. Select the newest and check the import window without falling back to an older event. A relay may reorder JSON object fields, so deserialize strict typed events and use the established canonical encoding for local evidence. Preserve exact signed content, existing 16 KiB event bound and strict offline input.

### Domain verification

Use [NIP-05](https://github.com/nostr-protocol/nips/blob/master/05.md) for lowercase ASCII local parts and public DNS domains. Use a typed identifier and reject URL syntax, IP literals and invalid labels. Resolve once, reject any non-public result and pin checked addresses in a dedicated reqwest HTTPS client retaining hostname verification. Disable redirects and proxies. Limit response bytes and total time including DNS. Fetch only `https://<domain>/.well-known/nostr.json?name=<local>`, require success and an unambiguous exact lowercase hexadecimal mapping. Ignore relay hints. A domain alone could redirect a name, so verify the latest signed kind 0 event for the mapped account and require exact nip05 equality. Keep public-address policy and TLS verification intact in production. Test through controlled loopback TLS and certificate fixtures with test-only injection.

### Publication

Use `discover publish --relay <url> [--nip05 user@domain]`. Require the primary signer under the existing exclusive profile lock. Warn about public account, active and withdrawn peer identifiers. Expose account hex through offline `devices list`. For a requested name, check HTTPS mapping and query existing metadata before any publication. Reuse an existing matching profile unchanged. Reject existing unrelated metadata. Only if the selected relay reports no profile, sign a minimal kind 0 containing the name. Require positive OK for the exact ID of each submitted EVENT. Use the existing owner renewal path for a durable signed roster. Report partial failure because remote writes cannot be rolled back.

### Lookup and grants

`discover lookup <identifier> --relay <url>` performs no local bootstrap. Render the same verified account and device details as inspection. `discover add <identifier> <expected-npub> --relay <url>` retrieves and validates fresh evidence before opening the profile. Require independent confirmation even for a name. Reuse the offline confirmation and repository path, including the final freshness check, warnings before saving and rejection of rollback or resurrection. Avoid a separate network-derived allowlist.

## Risks / Trade-offs

- An unexpected key from the user or domain could leak a lookup to the relay. Compare against the independently supplied npub immediately after parsing or HTTPS resolution, before any relay exchange. Recheck the author at admission.
- Output can fail independently of relay writes. Warn before sending, then finish the intended exchanges without intermediate output. Preserve confirmed event IDs in errors on partial success or failed final reporting. Surface inspection and approval output errors without panicking.
- Cancelling async DNS does not cancel a blocking system resolver. Discovery bounds runtime shutdown to 100 ms after completion or failure so a stuck resolver cannot hold the process open indefinitely.
- A relay can omit newer data or metadata. First lookup cannot establish global freshness. Local accepted revision history protects later imports. A new kind 0 may supersede unseen profiles elsewhere. Warn owners to check their relay choice before opting into name publication.
- Publication and domain queries reveal identifiers. Describe forwarding, caching, expiry, manual republication and explicit re-import after revocation. Verification uses isolated profiles and local servers only.
- Network failures may occur after a relay accepted an event. Report what was acknowledged without claiming global propagation or deletion.

## Migration Plan

Deploy additive CLI operations with no persistent schema change. Existing clients can continue private exchange. Removing discovery commands leaves local grants intact and cannot erase events already distributed.
