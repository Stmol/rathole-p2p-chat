# Spec Delta

## ADDED Requirements

### Requirement: Grouped connection diagnostics

The contact row SHALL show Connected when any approved device has a live local handshake, otherwise Connecting while any is connecting, otherwise Not connected. Details SHALL preserve each device's own account association where verified, identity, connection state, path, address, duration and recovery diagnostics. A handshake SHALL imply neither presence nor permission to send at the remote device.

#### Scenario: Mixed device states

- **WHEN** a primary is reconnecting and a linked device is connected over a relay
- **THEN** the row shows Connected and only the linked device shows that relay address and live duration
- **AND** if the linked device disconnects while the primary is still connecting, the row shows Connecting with no stale active path

#### Scenario: Device-specific controls

- **WHEN** the user inspects, copies the identity of, reconnects or removes one approved device
- **THEN** the operation applies only to that device and cannot select a destination for sending
- **AND** other devices retain independent diagnostics, grants and the shared conversation

#### Scenario: Whole-contact removal

- **WHEN** the user explicitly confirms removal of an entire verified contact instead of a single device
- **THEN** the client removes the active row and revokes all its grants together, including a reconnecting device
- **AND** retained evidence and delayed chat events cannot restore the row or permissions

#### Scenario: An independent device starts connecting

- **WHEN** a device-only contact starts connecting before a pending removal is applied
- **THEN** the application refuses removal and preserves its grant
