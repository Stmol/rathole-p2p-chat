## ADDED Requirements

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
