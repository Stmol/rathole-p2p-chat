# Spec Delta

## ADDED Requirements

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

## MODIFIED Requirements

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
