# nostr-discovery Specification

## Purpose

Let account owners publish signed device information voluntarily so others can find a verified roster by public key or domain identifier.

## Requirements

### Requirement: Explicit publication

Only the primary SHALL publish a renewed, signed roster after explaining disclosure of current and withdrawn IDs and retention by others. Consent SHALL cover the exact signed event and selected relays. Publication starts off. Only a matching positive acknowledgement SHALL confirm a relay's acceptance.

#### Scenario: Publish an account

- **WHEN** the owner runs `rathole discover publish --relay <url>`
- **THEN** the client sends the signed roster without profile metadata only to that relay, checks the acknowledgement for that event ID and schedules no retries

#### Scenario: No automatic publishing

- **WHEN** a user starts chat, creates an invitation or changes device membership without a separate publication request
- **THEN** those actions initiate no new publication, grant no lookup permission and never queue a private invitation
- **AND** invitation and membership changes initiate no relay lookup
- **AND** only separately authorised due friend checks can resume automatic lookup at chat startup

#### Scenario: Unauthorised or incomplete publication

- **WHEN** a secondary requests publication, a relay refuses an event or an acknowledgement is missing or mismatched
- **THEN** the operation fails visibly and cannot claim complete publication

#### Scenario: Reporting failure after acceptance

- **WHEN** a relay acknowledges an event but command output cannot be written
- **THEN** the client finishes the intended publication exchanges without an intervening report and returns an error identifying the acknowledged events

### Requirement: Verified relay lookup

Discovery SHALL use only permitted WSS relays with plaintext WS restricted to literal loopback IPs. Explicit CLI operations SHALL use only the supplied relay. A reviewable roster SHALL require a matching complete subscription, verified author, ID, signature, exact Rathole scope, valid device consents, consistent revision and withdrawals and a current import window.

#### Scenario: Find by npub

- **WHEN** a user runs `rathole discover lookup <npub> --relay <url>` and the relay returns valid revisions and duplicates followed by matching end of stored events
- **THEN** the client shows the newest verified roster, account, active and withdrawn IDs, revision and expiry without creating an identity or changing permissions

#### Scenario: Reject unreliable results

- **WHEN** responses to the single-relay command are malformed, forged, conflicting, out of scope, incomplete or over limits, or the latest roster is missing, future dated or expired
- **THEN** the command fails without trusting an older result or granting permissions

#### Scenario: Blocked DNS during shutdown

- **WHEN** a discovery request times out while the system resolver is still blocked
- **THEN** the command bounds its shutdown wait and reports failure

### Requirement: Domain identity verification

A NIP-05 lookup SHALL require the canonical domain's HTTPS key mapping and a matching signed latest kind 0 profile from that key. The client SHALL reject unsafe destinations and redirects, use only validated addresses, ignore mapping relay hints and bound responses and waiting time. Only a matching EOSE can complete the profile subscription.

#### Scenario: Find by verified name

- **WHEN** lookup of `user@domain` returns the exact mapped key and its signed profile names that identifier
- **THEN** the client verifies and shows that account's signed roster

#### Scenario: Refuse unsafe or inconsistent names

- **WHEN** an identifier is invalid, a DNS result is non-public, TLS verification fails, the server redirects or the mapping and profile do not agree
- **THEN** discovery fails without using an alternate relay outside the request or granting access

#### Scenario: Incomplete profile evidence

- **WHEN** a matching complete profile competes with a newer signed profile lacking EOSE or distinct signed profiles share the latest timestamp
- **THEN** the address remains unverified even if the roster query completed
- **AND** a malformed or mismatched latest signed profile cannot be replaced with an older match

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

### Requirement: Concurrent search and evidence

Application searches SHALL disclose destinations before dispatch, query the selected bounded set concurrently under one deadline and wait for every source or that deadline. Each result SHALL distinguish complete, empty, unavailable, incomplete and invalid sources. Search SHALL never modify grants or depend on chat transport.

#### Scenario: Insufficient evidence capacity

- **WHEN** the current profile cannot retain up to 64 additional events per selected subscription within 2,048 evidence rows
- **THEN** the request fails before network access so an overflow cannot discard a signed conflict and permit a replay

#### Scenario: Withdrawal before disconnect

- **WHEN** A completes R1 and B supplies a verified R2 withdrawing a device before disconnecting without matching EOSE
- **THEN** neither revision is reviewable until a complete subscription supplies R2 or a valid successor preserving the withdrawal, including across subsequent searches

#### Scenario: Signed conflict or invalid state

- **WHEN** distinct signed rosters share a revision or a newer authenticated in-scope event has invalid content, consent, timing or withdrawal continuity
- **THEN** the client reports the conflict or error and refuses the disputed state and older fallback even if the source failed later
- **AND** accepted local evidence and removals remain authoritative for grants

#### Scenario: Forged newer claim

- **WHEN** A completes R1 while B supplies a forged higher revision or another author's event
- **THEN** the client identifies B's failure without advancing history, fabricating a conflict or blocking otherwise eligible R1

#### Scenario: Partial availability

- **WHEN** one source completes with the latest valid event and another times out without stronger evidence
- **THEN** review becomes available with the incomplete source identified when the window closes
- **AND** if all sources fail, existing authorised chat continues and no review is offered

### Requirement: Address reassignment

Address refresh SHALL preserve the pinned account, conversation, alias and grants. Only a valid changed HTTPS key mapping SHALL establish reassignment. Rechecking SHALL never follow a replacement key automatically.

#### Scenario: Recheck through an outage

- **WHEN** HTTPS times out and a later check verifies the same mapping and signed latest profile
- **THEN** the binding survives with verification unavailable until successful verification restores the verified state

#### Scenario: Reassigned name

- **WHEN** verified HTTPS now maps the bound name to another key
- **THEN** the client removes the binding and badge durably and returns a notification for the original contact before looking up any replacement
- **AND** use of the new key requires separate review

### Requirement: Controlled profile sharing

Application services SHALL accept bounded npub, nprofile and NIP-05 input without echoing private keys. Untrusted hints SHALL require safe public destination checks and separate approval outside the permitted search set. Sharing SHALL default to bare npub and require explicit approval of the previewed public URLs for nprofile.

#### Scenario: Preview and export

- **WHEN** settings include one approved public hint, a private relay and a token-bearing URL
- **THEN** decoding the optional export reproduces exactly the previewed account and only that approved hint
- **AND** search and publication permissions alone include no hints

#### Scenario: Untrusted destinations

- **WHEN** a profile suggests an additional public relay or a destination resolving to any non-public address
- **THEN** the public relay receives no search without permission and the unsafe destination is never contacted through the hint

### Requirement: Scoped publication lifecycle

The primary SHALL send identical approved roster bytes to each selected relay and report complete, partial or unconfirmed publication. Only explicitly authorised bounded retries SHALL survive restart. The client SHALL expose impending renewal and expiry without renewing automatically or expiring existing grants.

#### Scenario: Partial acknowledgement

- **WHEN** only A acknowledges the current event and B fails
- **THEN** the result is partial and only B can be retried under the existing consent
- **AND** zero confirmations remain unconfirmed and all confirmations mean complete

#### Scenario: Superseded retry

- **WHEN** R1 is scheduled and R2 withdraws a device before restart
- **THEN** R1 is never retried, a late OK for R1 cannot confirm R2 or another relay and R2 requires its own consent

#### Scenario: Lost eligibility

- **WHEN** primary authority, consent, relay selection, event currency, retry budget or freshness is lost
- **THEN** subsequent attempts stop including after restart and disabling publication does not claim deletion of remote copies

### Requirement: Profile clipboard actions

Copy Nostr ID and the default Share profile action SHALL copy only the canonical bare npub offline. Optional nprofile sharing SHALL require a separate selection and explicit confirmation of the exact full account key and ordered public relay hints for that copy.

#### Scenario: Mixed destinations

- **WHEN** a user selects one safe public hint alongside available private destinations and an unsafe token-bearing candidate is supplied
- **THEN** only the selected checked public URL appears in the export preview and decoding the confirmed clipboard value reproduces that preview exactly
- **AND** opening Share profile again defaults to bare npub regardless of earlier choices or relay preferences

#### Scenario: Cancelled, unsafe or failed copy

- **WHEN** selection changes, validation fails or review closes before approval
- **THEN** no stale or unsafe result writes the clipboard and any changed selection needs new review
- **AND** a clipboard write failure is reported without a success message or substitute output

### Requirement: Interactive publication consent

Only the primary SHALL be able to prepare, approve, refresh or stop publication. Before approval the TUI SHALL show the npub, exact selected destinations and retry choice per selected event, any proposed public name fields and any selected device list's active and withdrawn counts, revision and expiry. It SHALL explain that a published roster links current and withdrawn device identifiers to the account and disabling sends cannot erase retained copies.

#### Scenario: Owner review

- **WHEN** the owner requests publication from setup or Profile with configured eligible destinations
- **THEN** the same Publish profile flow offers those targets without requiring URL entry and defaults to no retries and neither event nor its recipients selected
- **AND** only explicit confirmation of the reviewed events, destinations and retry choices permits dispatch, independently of local naming, sharing and search

#### Scenario: Choosing a route

- **WHEN** the owner decides where to publish
- **THEN** the TUI explains how to make a chosen relay eligible in Nostr settings, choose an index that accepts public profiles for the name and select device recipients separately for lookup by key
- **AND** it explains that receipt cannot guarantee indexing, replication or reachability and offers sharing the Nostr ID as a way to bypass name search
- **AND** the guidance never adds, probes, selects or authorises a destination

#### Scenario: No valid decision

- **WHEN** no destination is eligible, the review is cancelled, a linked device attempts an owner action or role, event, eligibility, selection, freshness or retry choice changes before approval
- **THEN** no new publication is authorised and the client explains any refusal

#### Scenario: Refresh and stop

- **WHEN** a device publication enters its final day or expires
- **THEN** Profile distinguishes renewal due and expired, preserves existing grants and directs the owner to Publish profile for fresh review
- **AND** stopping either publication cancels its pending work durably without claiming remote removal or preventing independent search

#### Scenario: Mixed results

- **WHEN** only the name or only the device list receives confirmations, or only some recipients confirm
- **THEN** Profile identifies each item's coverage, relay results, any scheduled retry and corresponding stop control under Publication during chat
- **AND** the same Publish profile action remains the route for a fresh decision on either item without silently reauthorising the other
- **AND** leaving a review grants no new consent and closing Profile does not itself stop previously authorised work

#### Scenario: Superseded local name publication

- **WHEN** a friend lookup of the owner's account withdraws an approved name publication based on newer or unsafe signed evidence
- **THEN** Profile reflects the committed withdrawal including the absence of a stale stop control, even when the lookup reports a failure
- **AND** the separate device publication and unrelated approvals remain unchanged

#### Scenario: Incomplete preparation

- **WHEN** one selected event cannot be prepared
- **THEN** neither event is approved or sent by the request and a subset requires a new explicit choice and review

### Requirement: Safe public name replacement

The primary SHALL compare retained signed profile history with bounded kind 0 results from disclosed search and selected name publication relays before signing a TUI update. The client SHALL verify author, signature, event ID, creation time and matching completion of the latest result, disclose incomplete coverage and preserve unrelated fields and tags.

#### Scenario: New name

- **WHEN** no profile is known and all selected sources return complete empty responses from at least two distinct destinations
- **THEN** the owner can review a new profile with the chosen public text in name and display_name
- **AND** a lone empty source cannot authorise a minimal replacement

#### Scenario: Editing a profile

- **WHEN** the latest valid profile is confirmed by a complete query and another source is unavailable without stronger evidence
- **THEN** the review identifies the unavailable source and the previous and proposed display name, preserves any existing handle and fills a missing handle from the draft
- **AND** the replacement has a strictly later timestamp even for edits in the same second and retains nip05, biography, pictures, extensions and tags

#### Scenario: Uncertain replacement

- **WHEN** the latest profile is conflicting, malformed, future dated or lacks a complete winning query
- **THEN** the client refuses replacement without falling back to an older or minimal document

#### Scenario: Recover an unconfirmed profile

- **WHEN** all sources complete without confirming the currently approved event and supply no conflicting or newer evidence
- **THEN** the owner can explicitly review and approve the identical retained signed bytes for the same public name
- **AND** changing the name still requires a complete winning query

#### Scenario: Superseded by unsafe content

- **WHEN** a signed successor or competing profile contains possible key material during CLI or interactive publication
- **THEN** the client cancels pending name sends and withdraws obsolete approval durably without saving the unsafe body
- **AND** a cached profile alone cannot authorise replay after restart or withdrawal

#### Scenario: CLI interoperability

- **WHEN** the explicit single-relay NIP-05 command encounters a known profile
- **THEN** missing or different nip05 still blocks named publication and an empty relay cannot cause loss of locally known metadata
- **AND** if the local profile contains other fields or tags, an empty relay requires interactive review and receives no event from this command
- **AND** a later interactive rename retains any NIP-05 value published by the command
- **AND** a valid short local name with a secret-like prefix is allowed only as the top-level NIP-05 address, independently of JSON formatting

#### Scenario: All approved destinations withdrawn

- **WHEN** the owner disables publication to every previously approved name destination and later enables a relay
- **THEN** retained event bytes and disabled targets alone cannot permit replay, including after restart
- **AND** replacement requires a fresh complete winning query and explicit approval under Safe public name replacement

### Requirement: Independent publication dispatch

The application SHALL retain the exact approved kind 0 and kind 32187 events with independent destinations, outcomes, retry choices and stop controls. Only devices SHALL use the seven-day import window. A matching positive acknowledgement SHALL establish receipt at that destination alone.

#### Scenario: Independent results

- **WHEN** the same relay accepts only one of the two kinds
- **THEN** the client identifies which event succeeded and which failed without claiming search visibility
- **AND** only eligible transient failures resume with remaining budget after restart using the identical approved bytes regardless of private draft changes

#### Scenario: Lost consent

- **WHEN** one event is superseded or stopped or an approved target is removed
- **THEN** affected work stops across restart, late acknowledgements cannot confirm another attempt and all unaffected approvals remain independent

### Requirement: Publication during chat

The running TUI session SHALL drive authorised work independently of Profile visibility, display durable per-relay results and keep chat responsive during slow or unavailable discovery. Restart SHALL resume eligible retries automatically only within the approved scope and remaining budget.

#### Scenario: Partial success across restart

- **WHEN** A acknowledges the approved event, B has a transient failure and the user restarts with retries authorised
- **THEN** Profile shows partial coverage, each outcome and any next attempt, and only B resumes when due without reopening Profile
- **AND** zero confirmations remain unconfirmed, all targets confirmed means complete and no relay response establishes global visibility

#### Scenario: Ineligible work

- **WHEN** retries were declined, exhausted or stopped, a target is removed, authority is lost or a newer roster withdraws a device
- **THEN** no affected retry runs even after restart and delayed acknowledgements cannot update another event, attempt or destination
- **AND** startup, private invitations and membership changes create no new publication

#### Scenario: Background work

- **WHEN** a hint check or relay exchange stalls and the user returns to chat
- **THEN** existing permitted conversations continue processing input, incoming text, sends and receipts without waiting for discovery
- **AND** obsolete results cannot reopen a dismissed review or grant consent

### Requirement: Interactive friend search

Add friend SHALL accept a public npub, nprofile, NIP-05 address or public name and preview destinations before search. Search SHALL grant no access, initiate no publication and remain independent of live chat.

#### Scenario: Destination consent

- **WHEN** a user prepares a direct search
- **THEN** the TUI explains which operators learn the public key and which domain receives the local name, with configured search relays ready without manual URL entry
- **AND** extra hints start unchecked, require per-request consent before DNS or contact, and never become saved preferences
- **AND** an empty selection cannot silently enable any destination

#### Scenario: Unsafe input

- **WHEN** the user types or pastes secret material or malformed input
- **THEN** the TUI rejects it without disclosing secrets on screen, in diagnostic output or over the network

#### Scenario: Bounded search

- **WHEN** sources finish or the common deadline expires
- **THEN** the TUI reports source outcomes and distinguishes no record, expired publication, unavailable relays, incomplete evidence, conflicting records and invalid signatures
- **AND** only a result eligible under Concurrent search and evidence can open review, with partial coverage disclosed

#### Scenario: Cancel or replace

- **WHEN** a user dismisses review, cancels a slow request, replaces its input or changes search policy
- **THEN** obsolete work stops and late results cannot reopen review, change a binding or grant permission
- **AND** existing chat processes input, incoming text, sends and receipts during search and outages

### Requirement: Signed names during friend lookup

Interactive friend search SHALL request kind 0 and the Rathole roster for the same key concurrently on approved relays under the existing deadline and cancellation policy. A public name SHALL require a bounded, authenticated, non-future profile for that account, with a unique latest event ID confirmed by a complete subscription against retained history. Only address lookup SHALL require the matching NIP-05 proof.

#### Scenario: Key with a display name

- **WHEN** a user approves the search destinations for an npub or nprofile and a relay confirms a signed display_name without nip05 and a valid roster
- **THEN** review shows the public name and full account key before granting access
- **AND** the lookup contacts no address domain or unapproved relay

#### Scenario: Optional profile unavailable

- **WHEN** a key search confirms the roster but the profile is missing, unavailable, unsafe, conflicting, malformed, future dated or lacks matching completion
- **THEN** the roster stays reviewable with the profile outcome disclosed and no unconfirmed name presented as a fresh result
- **AND** an older profile cannot supersede stronger authenticated evidence

#### Scenario: Evidence capacity determines the selected subscriptions

- **WHEN** direct lookup has capacity for every roster subscription under Concurrent search and evidence but insufficient capacity to include every optional profile subscription
- **THEN** the client excludes optional profiles before dispatch, explains the omission and queries only rosters
- **AND** if mandatory subscriptions cannot fit, including both kinds for address search, the request fails before network access

#### Scenario: Address selects the key

- **WHEN** a user searches by address
- **THEN** only a successful HTTPS mapping permits querying the matching key and both subscriptions share the remaining deadline
- **AND** a missing, mismatched or disputed signed address blocks verification regardless of any public name, and a new address approval requires independent comparison of the full key

### Requirement: Friend profile lifetime

The client SHALL keep candidate names outside the friend cache until approval. A user-requested lookup for an active account MAY update the signed profile independently of any device decision. Profile data SHALL never grant access, rewrite a private alias or establish an address by itself.

#### Scenario: New friend or device conversion

- **WHEN** a search offers a signed profile for an account without active grants
- **THEN** cancelling leaves no friend cache entry and only required signed history may persist
- **AND** confirming a new friend or linking an independent contact saves the eligible profile with the reviewed grants and restores the name on restart

#### Scenario: Existing friend

- **WHEN** the user reviews destinations and refreshes devices for a pinned friend
- **THEN** a confirmed rename or removal of public name fields updates the same contact even when the roster is unchanged or new device permissions remain unapproved
- **AND** grants, local alias, live conversation and pending submissions remain unchanged by the name update

#### Scenario: Interrupted or unsolicited lookup

- **WHEN** a profile opens, upgrades, loses a contact or cancels an outstanding request
- **THEN** startup and upgrade do not initiate friend name searches without separate background consent and obsolete results cannot repopulate the cache, restore a badge or change permissions

### Requirement: Interactive refresh

Users SHALL be able to refresh devices and public names by pinned key independently of address availability and recheck a bound address. Refresh SHALL expose pending device changes without applying any change to permissions automatically.

#### Scenario: Pending devices

- **WHEN** a refresh finds a new device or a withdrawal
- **THEN** the TUI offers the differences for explicit account approval and communicates that the current local grants remain until the user applies the update or removes access

#### Scenario: Verification interrupted

- **WHEN** a stored address lacks a current verification after restart or rechecking times out
- **THEN** the association remains with Verification unavailable and no verified badge until the same mapping and signed latest profile are verified again

#### Scenario: Signed address disappears

- **WHEN** a newer signed profile drops or changes the address that currently has a verified badge
- **THEN** verification becomes unavailable while the historical association remains available for explicit recheck
- **AND** a key lookup cannot establish or restore a badge, change the pinned key or follow a new address

#### Scenario: Domain changes the key

- **WHEN** an address recheck confirms reassignment
- **THEN** the TUI warns the user, removes the badge and identifies the original contact and pinned account without querying or adding the replacement
- **AND** the association remains absent after restart and the original account, grants and live conversation stay intact

### Requirement: Current destinations during live edits

A change to relevant relay preferences SHALL invalidate affected search, refresh, sharing and publication reviews before further action. The next preview SHALL reflect the current verified policy. If policy cannot be verified, the session SHALL suspend affected actions with a visible explanation.

#### Scenario: Changed selection during work

- **WHEN** a configured search destination changes during lookup or a relevant relay changes during hint checking or publication review
- **THEN** obsolete work stops and a late result or old confirmation cannot reopen review, change a binding, grant access, send, approve or copy
- **AND** restoring identical preferences still requires fresh review and no replacement destination is contacted automatically

#### Scenario: Independent search and publishing

- **WHEN** a user enables search for A and publication eligibility for B
- **THEN** the next configured search preview includes A and excludes B if search is off there
- **AND** B becomes available for primary publication review without gaining approval, retries or automatic inclusion in a shared profile
- **AND** changing only search does not revoke existing authorised publication

### Requirement: Consent withdrawal across settings failures

Disabling publication eligibility or removing a destination SHALL withdraw its authorisation durably before saving the changed policy. The client SHALL disclose any withdrawal separately from the settings outcome. Neither rollback nor later eligibility SHALL restore withdrawn consent.

#### Scenario: Removal during a submission

- **WHEN** a selected target is disabled while a submission or retry is pending
- **THEN** the client cancels affected work, prevents further sends to that target across restart and never attributes late receipts to new work
- **AND** it makes no claim to retract transmitted data and retains independent decisions for still authorised destinations

#### Scenario: File write fails after withdrawal

- **WHEN** withdrawal succeeds but the settings file cannot be replaced
- **THEN** the TUI shows the unchanged preference and explains that fresh approval is required
- **AND** no retry resumes for the withdrawn target after restart, re-enabling or re-adding it

#### Scenario: Withdrawal cannot be verified

- **WHEN** the client cannot establish the durable outcome of a required withdrawal
- **THEN** it refuses the settings replacement, stops affected publication and reports the need for recovery without claiming success

### Requirement: Profile-only friend refresh

Users SHALL be able to request a one-time profile check from an active account friend's details. Manual and scheduled name checks SHALL request only kind 0 for the pinned account on approved relays. Neither path SHALL contact an address domain, follow relay hints, request a roster, publish data or change access.

#### Scenario: Manual request

- **WHEN** a user requests a name check without daily consent
- **THEN** the TUI shows the pinned account and exact current search destinations and explains the key disclosure before dispatch
- **AND** cancelling before confirmation, having no destinations or using obsolete approval sends nothing and confirmation authorises only this request
- **AND** combined device lookup and address verification remain separate actions

#### Scenario: Ineligible contact or insufficient capacity

- **WHEN** the contact is device-only, has no active grants or storage lacks 64 free evidence rows per selected relay within the 2,048 row limit
- **THEN** no query starts and any manual refusal identifies the reason
- **AND** a capacity refusal on a due check reports failure and defers the next attempt without discarding history

### Requirement: Daily profile consent

Background checks SHALL start disabled and require explicit consent on this installation, independent of lookup, sharing and publication. Only selected, currently search-enabled relays SHALL receive automatic queries. The user SHALL be able to inspect and stop this permission independently of publication.

#### Scenario: Review recurring disclosure

- **WHEN** a primary or linked user considers enabling background checks
- **THEN** the initial selection is empty and the review explains which operators learn the keys of all current and future active account friends, immediate first checks, daily checks and failure retries
- **AND** only confirmation of a current, nonempty selection authorises queries to those exact destinations

#### Scenario: Settings change

- **WHEN** A is approved and B is newly enabled for search
- **THEN** B receives no automatic requests until separately approved
- **AND** removing A or disabling search there withdraws its permission before replacing settings, even if file replacement subsequently fails
- **AND** restart, re-adding A or restoring its search eligibility cannot restore a withdrawn permission

#### Scenario: Stop or loss of policy

- **WHEN** the user stops automatic checks or the approved set becomes empty
- **THEN** scheduled work is cancelled and successful withdrawal clears consent and schedules across restart without erasing cached names or modifying grants
- **AND** an unverified policy or uncertain withdrawal suspends affected checks and reports the error without claiming success

### Requirement: Scheduled checks during chat

The running session SHALL check eligible friends when due without reopening Profile. It SHALL preserve a separate next eligible time and success, empty or failure result for each automatically checked friend across restarts. Manual operations and open approvals SHALL take priority over background reads and writes.

#### Scenario: Daily wake and restart

- **WHEN** a friend first becomes eligible under daily consent or a check falls due while chat runs
- **THEN** the client checks one eligible account at a time and schedules the next check 24 hours after success or complete emptiness
- **AND** restart honours that time and checks an overdue account once without replaying missed intervals

#### Scenario: Bounded retries

- **WHEN** a scheduled check fails
- **THEN** the first failure allows one retry after an hour and consecutive failures defer further checks for 24 hours each
- **AND** restart preserves the delay and a failed schedule write cannot cause repeated immediate requests

#### Scenario: Foreground operation

- **WHEN** a manual lookup, destination review or approval overlaps scheduled work
- **THEN** background work yields and does not commit during the review or invalidate its confirmation
- **AND** after foreground completion eligible work resumes and chat can process input, messages and receipts throughout

#### Scenario: Obsolete result

- **WHEN** an in-flight check is cancelled or its account, grants, consent or search policy changes
- **THEN** the late result cannot change evidence, cached data, verification or schedules even if the previous selection is later restored
- **AND** removing the final grant prevents further checks for that friend and a later regrant cannot accept the old result

### Requirement: Safe profile refresh outcomes

The client SHALL apply only a safe, authenticated, non-future profile confirmed as the unique latest event against retained evidence by a matching complete subscription. It SHALL preserve roster conflicts, withdrawal history, required predecessors and address evidence through every profile-only refresh. A name check SHALL never change a private alias, pinned key, address binding, grant, conversation or publication approval.

#### Scenario: Confirmed rename or name removal

- **WHEN** a complete subscription confirms a newer signed profile with a replacement name or no name fields
- **THEN** the new public name or its absence survives restart, the existing label policy applies and the same conversation retains pending messages
- **AND** dropping or changing a verified address clears its badge and only a separate successful address recheck can restore it

#### Scenario: Unconfirmed cache

- **WHEN** all subscriptions complete empty or the latest profile cannot be confirmed
- **THEN** the prior cached name remains available as stale and complete emptiness is reported separately from failure and success
- **AND** the client preserves safe authenticated conflict and incomplete evidence across restart, refuses fallback to older events and never persists a body rejected for possible secret material

#### Scenario: Partial coverage and failed storage

- **WHEN** one source confirms the unique latest event and another fails without stronger evidence
- **THEN** the confirmed result can be used with incomplete coverage disclosed
- **AND** a failed write requires reconciliation of the committed history, cache and applicable schedule before reporting the result

### Requirement: Private friend input classification

Add friend SHALL classify submitted input locally before any disclosure. Only safe, visible free text within the 128-byte public name limit SHALL qualify for name search. The client SHALL keep unclassified input masked, reject unsafe input without echo and never log or persist queries or candidate lists.

#### Scenario: Identifier or unsafe paste

- **WHEN** input contains secret prefixes in any case or position, raw 64-digit hexadecimal keys, transport IDs, malformed public identifiers, unsafe controls or misleading directional formatting
- **THEN** the client rejects it without displaying the value, including in errors, or sending any DNS, HTTP or relay request
- **AND** an invalid identifier never falls back to free text

#### Scenario: Identifier routing

- **WHEN** a user submits an npub, nprofile or address-like input
- **THEN** only the corresponding strict direct lookup can proceed after validation and destination consent
- **AND** typing, pasting and previewing alone cause no network requests

### Requirement: One-time profile index consent

The client SHALL offer configured search relays and the optional wss://relay.ditto.pub/ index for explicit selection on each name query. It SHALL disclose who receives the text and require confirmation of a nonempty selection before DNS or dispatch. The query SHALL grant no durable permission.

#### Scenario: Search by name

- **WHEN** the user submits a public name
- **THEN** index choices start unchecked and the preview identifies the text and exact destinations
- **AND** only confirmed operators receive a NIP-50 kind 0 search with limit 20, without disclosing any contact list or requesting devices

#### Scenario: Independent destinations

- **WHEN** a search is cancelled, fails or completes
- **THEN** settings, ordinary lookup destinations, publication, sharing and daily consent remain unchanged
- **AND** direct lookup remains available without the optional index or an implicit fallback

### Requirement: Bounded public name candidates

The client SHALL keep at most 20 distinct matching accounts in the result list, in memory only. Each match SHALL have a valid kind 0 author, event ID and signature, safe metadata and a unique non-future latest event confirmed by matching EOSE. The client SHALL compare the query locally as a Unicode case-insensitive substring of name or display_name after choosing the latest version.

#### Scenario: Namesakes and unrelated events

- **WHEN** several relays return two different accounts named Bob, repeated copies, mixed-case Cyrillic matches or biography-only hits
- **THEN** each matching account appears once with a public name and a distinguishing key fragment
- **AND** biography-only hits, unrelated names and unauthenticated events cannot supply candidates

#### Scenario: Stale or incomplete index

- **WHEN** a newer authenticated profile no longer matches, is invalid or lacks completion, or competing latest signed IDs exist
- **THEN** an older match cannot appear in its place
- **AND** a complete identical copy can confirm a valid interrupted result

#### Scenario: Coverage

- **WHEN** all selected relays respond or the common ten-second deadline expires
- **THEN** the client distinguishes explicit lack of search support, unavailability, incomplete or invalid responses and complete results with no local matches
- **AND** it discloses partial coverage and never presents failure as a complete empty result or relay-supplied errors as trusted text

### Requirement: Independent candidate verification

Selecting a name result SHALL initiate a separate destination review for a fresh lookup by author. The chosen key SHALL serve only as a filter. The client SHALL show the full npub and current findings before device approval and enforce independent comparison of a newly discovered key through the final access decision.

#### Scenario: Separate profile and device routes

- **WHEN** the user confirms the selected key and disclosed recipients
- **THEN** the client queries kind 0 and the Rathole roster for that key under the existing evidence, timing and cancellation rules
- **AND** only approved ordinary search relays receive roster requests and any additional approved index receives only the profile request
- **AND** a changed, missing or unconfirmed name is disclosed without presenting the index hit as current or verifying an address

#### Scenario: Unreachable account

- **WHEN** the chosen account has no usable signed Rathole roster on the approved relays
- **THEN** the client explains the lookup outcome and offers no device approval

#### Scenario: Two accounts named Bob

- **WHEN** the user selects one of two unfamiliar accounts named Bob or resolves a new NIP-05 address
- **THEN** approval stays disabled until independent comparison of the entire selected npub and requires separate explicit confirmation of the reviewed permissions
- **AND** a pinned-key confirmation or comparison with the other key fails even if the TUI is bypassed
- **AND** only an independently supplied trusted identifier or an already pinned account can use pinned confirmation

#### Scenario: Obsolete selection

- **WHEN** the request, selected account, permissions or relevant search policy changes or the user cancels
- **THEN** late results and stale selections or confirmations cannot resume the flow or alter access
- **AND** browsing alone never changes evidence, cached names, bindings or grants

### Requirement: Guided Add friend journey

In Contacts, f SHALL open or resume one Add friend flow. One masked field SHALL accept every Interactive friend search input. The preview SHALL identify the detected method and recipients before disclosure. The TUI SHALL explain how to continue without a name index or private alias.

#### Scenario: Method before dispatch

- **WHEN** a user submits a public name, NIP-05 address, npub or nprofile
- **THEN** the offline preview distinguishes text search, domain verification and direct account lookup, including which public identifier format was supplied
- **AND** it distinguishes configured recipients from any optional choices and shows what each receives without treating an index or hint as prior consent

#### Scenario: No useful name matches

- **WHEN** no index can be selected, selected sources lack text search, a query fails or the selected indexes return no matching profile
- **THEN** the TUI explains the observed outcome and how to ask for a trusted Nostr ID or address and use it in the same field
- **AND** it makes no claim that the person or profile is absent elsewhere, performs no automatic fallback and keeps direct lookup subject to its own destination review

#### Scenario: Profile without devices

- **WHEN** the selected account has no usable device list
- **THEN** the TUI distinguishes the public profile from the separately required Rathole device list and explains the relevant next step for missing destinations, missing records or expiry
- **AND** an index hit alone never enables approval

#### Scenario: Approval without an alias

- **WHEN** a user reviews a new friend on a regular or narrow terminal
- **THEN** review explains that a private alias is optional and available later from Friend details, without adding a required edit
- **AND** approval preserves Independent candidate verification, including access to the full npub and separate key comparison and device confirmation when required
- **AND** cancellation leaves the conversation and draft available without granting access

### Requirement: Safe publication interruptions

A failed Stop SHALL suspend dispatch for the affected kind in the session until a verified stop. Other kinds SHALL remain independent. A future roster revision SHALL block roster publication while allowing chat and Stop. Due targets in a round SHALL be reserved atomically.

#### Scenario: Withdrawal cannot commit
- **WHEN** a failed Stop leaves the prior approval intact
- **THEN** no new attempt starts for that kind and Profile warns that restart may resume work

#### Scenario: Clock correction
- **WHEN** a published roster is ahead of local time
- **THEN** Profile reports the clock issue without blocking local chat

#### Scenario: Reservation failure
- **WHEN** one reservation in a round fails
- **THEN** no target in that transaction consumes an attempt
