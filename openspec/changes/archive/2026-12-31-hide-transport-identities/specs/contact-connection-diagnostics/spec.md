## MODIFIED Requirements

### Requirement: Grouped connection diagnostics

The contact row SHALL show Connected when any approved device has a live local handshake, otherwise Connecting while any is connecting, otherwise Not connected. Details SHALL distinguish devices by stable local labels and preserve each device's verified account association where available, connection state, path, address, duration and recovery diagnostics. A handshake SHALL imply neither presence nor permission to send at the remote device.

#### Scenario: Mixed device states

- **WHEN** a primary is reconnecting and a linked device is connected over a relay
- **THEN** the row shows Connected and only the linked device shows that relay address and live duration
- **AND** if the linked device disconnects while the primary is still connecting, the row shows Connecting with no stale active path

#### Scenario: Device-specific controls

- **WHEN** the user inspects, reconnects or removes one approved device
- **THEN** the operation applies only to that device and cannot select a destination for sending
- **AND** other devices retain independent diagnostics, grants and the shared conversation
- **AND** the device and confirmation use distinguishable local labels with no device ID or device copy action

#### Scenario: Independent contact

- **WHEN** the user opens a previously stored device-only contact after restart
- **THEN** its alias or stable generic label identifies it without implying a verified account or roster role
- **AND** chat, rename, reconnect, removal and reviewed conversion remain available under existing permission rules without an account copy action

#### Scenario: Whole-contact removal

- **WHEN** the user explicitly confirms removal of an entire verified contact instead of a single device
- **THEN** the client removes the active row and revokes all its grants together, including a reconnecting device
- **AND** retained evidence and delayed chat events cannot restore the row or permissions

#### Scenario: An independent device starts connecting

- **WHEN** a device-only contact starts connecting before a pending removal is applied
- **THEN** the application refuses removal and preserves its grant
