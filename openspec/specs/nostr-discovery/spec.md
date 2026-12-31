# nostr-discovery Specification

## Purpose

Let account owners publish signed device information voluntarily so others can find a verified roster by public key or domain identifier.

## Requirements

### Requirement: Explicit publication

Only the primary SHALL publish a renewed, signed roster on explicit request to a selected relay. The client SHALL explain disclosure of current and withdrawn IDs and report success only after matching positive relay acknowledgement.

#### Scenario: Publish an account

- **WHEN** the owner runs `rathole discover publish --relay <url>`
- **THEN** the client sends the signed roster without profile metadata and checks the relay's acknowledgement for that event ID

#### Scenario: No automatic publishing

- **WHEN** a user starts chat, creates an invitation or changes device membership
- **THEN** the client makes no discovery requests and publishes nothing to Nostr

#### Scenario: Unauthorised or incomplete publication

- **WHEN** a secondary requests publication, a relay refuses an event or an acknowledgement is missing or mismatched
- **THEN** the operation fails visibly and cannot claim complete publication

#### Scenario: Reporting failure after acceptance

- **WHEN** a relay acknowledges an event but command output cannot be written
- **THEN** the client finishes the intended publication exchanges without an intervening report and returns an error identifying the acknowledged events

### Requirement: Verified relay lookup

Discovery SHALL use only the selected WSS relay, with plaintext WS permitted solely for literal loopback IPs. The client SHALL bound network work and require complete matching subscription results, valid event signatures and a fresh signed roster for the requested account and exact Rathole scope.

#### Scenario: Find by npub

- **WHEN** a user runs `rathole discover lookup <npub> --relay <url>` and the relay returns valid revisions and duplicates followed by matching end of stored events
- **THEN** the client shows the newest verified roster, account, active and withdrawn IDs, revision and expiry without creating an identity or changing permissions

#### Scenario: Reject unreliable results

- **WHEN** responses are malformed, forged, conflicting, out of scope, incomplete or over limits, or the latest roster is missing, future dated or expired
- **THEN** the command fails without trusting an older result or granting permissions

#### Scenario: Blocked DNS during shutdown

- **WHEN** a discovery request times out while the system resolver is still blocked
- **THEN** the command bounds its shutdown wait and reports failure

### Requirement: Domain identity verification

A NIP-05 lookup SHALL require the canonical domain's HTTPS key mapping and a matching signed latest kind 0 profile from that key. The client SHALL reject unsafe destinations and redirects, use only validated addresses, ignore relay hints and bound responses and waiting time.

#### Scenario: Find by verified name

- **WHEN** lookup of `user@domain` returns the exact mapped key and its signed profile names that identifier
- **THEN** the client verifies and shows that account's signed roster

#### Scenario: Refuse unsafe or inconsistent names

- **WHEN** an identifier is invalid, a DNS result is non-public, TLS verification fails, the server redirects or the mapping and profile do not agree
- **THEN** discovery fails without using an alternate relay or granting access

### Requirement: Optional name publication

The owner SHALL be able to read the public key in hexadecimal offline and opt into publishing a matching NIP-05 name. The client SHALL check the domain mapping and existing relay profile before publishing and preserve existing metadata.

#### Scenario: New name

- **WHEN** the owner hosts the key shown by `devices list`, supplies `--nip05 user@domain` on publication and the selected relay reports no profile
- **THEN** the client checks the mapping against the local account and requires acknowledgement of the minimal signed name profile as well as the roster

#### Scenario: Preserve an existing profile

- **WHEN** the selected relay already has a profile for that key
- **THEN** a matching name permits roster publication without writing metadata and a missing or different name blocks named publication

### Requirement: Relay URL credentials

Every discovery command SHALL reject credentials including empty userinfo in the relay authority and permit literal at signs in otherwise valid paths and queries.

#### Scenario: Relay routing data

- **WHEN** the relay is `wss://relay.example/@alice` or `ws://127.0.0.1/?name=a@b`
- **THEN** the client accepts the URL with the supplied path or query

#### Scenario: Embedded userinfo

- **WHEN** the URL contains userinfo such as `wss://@relay.example` or `wss://user:pass@relay.example/@alice`
- **THEN** validation fails before connection without echoing credentials
