# contact-connection-diagnostics Specification

## Purpose

Expose the active Iroh transport path, its concrete remote address, and the live duration of a contact's logical connection so users can understand how a connected contact is currently reached.

## Requirements

### Requirement: Connected contacts show selected path diagnostics

The contact details panel SHALL show the selected transport path and its remote address for a connected contact. The selected path SHALL describe the path currently used for application data, not merely a configured path mode.

#### Scenario: Connected contact uses a direct IP path

- **WHEN** a contact is `Connected` and the selected transport path is an IP path
- **THEN** the details panel shows the path as `Direct IP` and shows the selected remote IP socket address

#### Scenario: Connected contact uses a relay path

- **WHEN** a contact is `Connected` and the selected transport path is a relay path
- **THEN** the details panel shows the path as `Relay` and shows the selected relay URL or equivalent relay address

#### Scenario: Connected contact uses a custom or unknown path

- **WHEN** a contact is `Connected` and the selected path is custom or cannot be classified
- **THEN** the details panel shows `Custom` or `Unknown` respectively and does not substitute a different path type

### Requirement: Path migration is reflected while the session stays connected

The contact details panel SHALL update the selected path and remote address when the active transport path changes without requiring a new logical connection-state transition.

#### Scenario: Relay path migrates to direct IP

- **WHEN** Iroh selects a direct IP path after a relay path was selected and the contact remains `Connected`
- **THEN** the details panel changes to `Direct IP` and shows the new selected IP address while retaining the connected session duration

#### Scenario: Direct IP path migrates to relay

- **WHEN** Iroh selects a relay path after a direct IP path was selected and the contact remains `Connected`
- **THEN** the details panel changes to `Relay` and shows the new selected relay address while retaining the connected session duration

#### Scenario: No selected path is available

- **WHEN** the contact remains `Connected` but no selected path is available in the current diagnostic snapshot
- **THEN** the details panel shows `Unknown` with an unavailable address marker and does not infer a path from configuration or a previously selected path

### Requirement: Connection duration represents the logical connected session

The contact details panel SHALL show elapsed time from the transition into `Connected` for the current logical contact session.

#### Scenario: Contact becomes connected

- **WHEN** the contact transitions from `Connecting` to `Connected`
- **THEN** the duration starts at zero and increases while the contact remains logically connected

#### Scenario: Selected path changes during a connected session

- **WHEN** the selected path or its address changes while the contact remains `Connected`
- **THEN** the duration continues from the original `Connected` transition and is not reset

#### Scenario: Contact disconnects

- **WHEN** the contact transitions to `Not connected`
- **THEN** the duration is cleared and the panel no longer presents the previous session as active

### Requirement: Diagnostics are state-scoped and non-persistent

Path, address, and duration diagnostics SHALL be runtime information scoped to the current contact session and SHALL NOT alter contact storage, wire protocol data, or relay configuration.

#### Scenario: Contact is connecting

- **WHEN** the contact is `Connecting` and no connected session has been established
- **THEN** the panel shows a path-detection state and unavailable address and duration values

#### Scenario: Contact is not connected

- **WHEN** the contact is `Not connected`
- **THEN** the panel shows unavailable path, address, and duration values

#### Scenario: Application restarts

- **WHEN** the application restarts before a contact reconnects
- **THEN** no previous path, address, or duration diagnostic is restored from contact storage

### Requirement: Direct-only failures have actionable diagnostics

The client SHALL report the observed failure and explain how both peers can enable relay fallback. On macOS the details SHALL also suggest checking for a pending incoming connection prompt without attributing the timeout to a specific filter.

#### Scenario: An attempt times out on macOS

- **WHEN** a direct-only dial fails
- **THEN** the details show the error, a reminder about the incoming connection prompt and the Auto option
- **AND** the app does not change modes or firewall rules

### Requirement: macOS launch uses a verified host build

On macOS, `just dev` and `just run-direct` SHALL sign and verify the current host build at a staging path before replacing the shared client. Failure SHALL stop the launch and preserve the previous signed client.

#### Scenario: Cargo has a different default target

- **WHEN** a developer runs either recipe with a non-host Cargo default target
- **THEN** the recipe builds and signs the host artifact from that invocation

#### Scenario: Signing fails

- **WHEN** the requested signing identity cannot sign the executable
- **THEN** neither an old nor an unsigned client is launched
- **AND** the previous verified client remains unchanged

### Requirement: Relay controls reflect current configuration

Relay actions SHALL correspond to the current configuration. Public relay settings SHALL require an HTTP(S) or WebSocket URL with a host and no credentials, query or fragment. Diagnostics for submitted or rejected relay edits SHALL omit credentials and sensitive URL components.

#### Scenario: Relay list changes with a menu open

- **WHEN** a relay update arrives after a menu was opened
- **THEN** the menu cannot execute an action that contradicts its displayed label

#### Scenario: Sensitive input is refused

- **WHEN** a user submits a relay URL containing credentials or a secret query parameter
- **THEN** the URL is not accepted as public configuration and the secret is absent from application diagnostics, including queue errors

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
