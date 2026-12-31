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
