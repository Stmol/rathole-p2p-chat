# chat-submission Specification

## Purpose

Keep an outgoing message distinct from later edits and make its delivery outcome visible across connection changes.

## Requirements

### Requirement: Submission preserves draft boundaries

The client SHALL keep a pending submission separate from the next editable draft for that contact. Refusal before admission SHALL preserve the submitted text for manual retry without combining drafts.

#### Scenario: An admission response arrives after typing resumes

- **WHEN** a user submits A, types B and the application rejects A
- **THEN** both texts remain available separately and Enter cannot send their concatenation
- **AND** Ctrl+R in insert mode switches between the two drafts until one is admitted

#### Scenario: Navigation during admission

- **WHEN** the user navigates or edits while a submission is pending
- **THEN** the pending text cannot be accidentally edited or sent a second time
- **AND** successful admission preserves later edits

#### Scenario: Effect queue is unavailable

- **WHEN** the application queue is full or closed
- **THEN** the client reports the refusal and the text remains available for manual retry

### Requirement: Delivery outcomes survive runtime changes

The client SHALL show Delivered only for a valid acceptance receipt. It SHALL show an uncertain result as Unconfirmed without replaying the text. Rebuilding the transport SHALL preserve accepted inbound text, and cleanup failures SHALL be reported without restoring revoked contact access.

#### Scenario: A receipt is lost

- **WHEN** the exchange ends with an unknown outcome and the session reconnects
- **THEN** the original text remains unconfirmed and is never automatically resent

#### Scenario: A transport is replaced

- **WHEN** a transport accepts a message immediately before being replaced
- **THEN** the message reaches the chat once and stale connection events cannot replace the new session state

#### Scenario: Contact cleanup fails

- **WHEN** contact removal has revoked access and the old session fails to shut down
- **THEN** the client reports the cleanup failure and the peer remains unauthorized

### Requirement: One local conversation per contact

The client SHALL group all approved devices of one local contact in one selectable row with a shared transcript, unread count, scroll position and editable draft. It SHALL preserve selection and pending, retry and editable text separately across changes to that contact's alias, devices or verified association. Equal labels SHALL NOT merge contacts. Chat history and drafts SHALL remain local to the running session.

#### Scenario: Two senders and a draft

- **WHEN** messages from two devices of the same unselected contact arrive while its draft is saved
- **THEN** the single conversation shows both in local publication order, increments unread twice and retains the draft
- **AND** opening that conversation clears its unread count together and no other contact changes

#### Scenario: Contact projection changes

- **WHEN** an independent contact gains a verified association with multiple devices while its admission result is pending and later text has been typed
- **THEN** the same selected conversation retains its history, unread state, scroll, cursor and distinct texts across reordering
- **AND** a refusal preserves manual draft switching while an admission leaves the newer text editable

### Requirement: Grant-bound chat events

At local authorisation the client SHALL bind work to the authenticated endpoint, owning contact and unique continuous grant. Only that active grant SHALL permit admission and publication. Already accepted text and matching receipts SHALL retain their original attribution across revocation. Retired session observations SHALL NOT change live state. The client SHALL NOT infer earlier ownership from current endpoint permissions.

#### Scenario: Reassigned endpoint

- **WHEN** accepted text, a connection update and a matching receipt for A are delayed until A loses its grant and B obtains the same endpoint
- **THEN** A receives that accepted text once and only A's original outgoing submission settles
- **AND** the stale connection update is ignored and B's transcript, unread count, connection, routing and delivery state remain unchanged

#### Scenario: Original contact regains the endpoint

- **WHEN** the same events are released only after the endpoint passes from A to B and back to A with a fresh grant
- **THEN** A retains the accepted text once and the original submission result while B stays unchanged
- **AND** neither the obsolete status nor old receipts affect the fresh grant's connection, priority, rejection state or newer submissions

#### Scenario: Work still awaiting permission

- **WHEN** a queued send or inbound stream from an old session reaches the authorisation boundary after grant replacement
- **THEN** no new admission or inbound acceptance occurs under the replacement grant
- **AND** an admitted exchange never starts under a new grant even if both contact and endpoint match

#### Scenario: Receipts and post-admission changes

- **WHEN** a wrong receipt arrives or an exchange is interrupted without a valid matching outcome
- **THEN** the sender sees Unconfirmed without replay
- **AND** an explicit matching rejection instead remains visible as rejection, distinct from both Delivered and refusal before admission
