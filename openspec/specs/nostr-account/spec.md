# nostr-account Specification

## Purpose

Give a local profile a stable Nostr account and let users distinguish it from the device used for Iroh chat.

## Requirements

### Requirement: Automatic local account creation

The TUI and `rathole account` SHALL initialise a single local Nostr account per profile on first use and reuse it across launches without requiring a network service or publishing any identity.

#### Scenario: Upgrade with a device and contacts

- **WHEN** an existing device starts the TUI for the first time after upgrade
- **THEN** the client creates its account without changing the Iroh peer ID, existing contacts or chat permissions

#### Scenario: Concurrent first use

- **WHEN** two processes initialise a new profile concurrently
- **THEN** both successful starts identify the same account and device and subsequent starts reuse them

#### Scenario: Unrelated commands

- **WHEN** help, version or an existing placeholder command runs
- **THEN** no account is created

### Requirement: Account credential protection

An owner profile SHALL store an independent account secret only in the OS keychain or derive a distinct development account key from the existing development secret without another secret file. A linked profile SHALL verify its public authorisation and use only its local device credential for transport, without requiring the owner's account secret.

#### Scenario: Secure storage fails

- **WHEN** the keychain refuses account access
- **THEN** startup fails with the operation and no secret in diagnostics, without falling back to a file

#### Scenario: Development restart

- **WHEN** development launches twice with the same device key
- **THEN** both runs return the same account and the only plaintext secret file remains device.key

#### Scenario: Linked startup

- **WHEN** a linked profile restarts with a valid signed authorisation for its stored device
- **THEN** the active account is the signing owner's npub without loading a local account signer

### Requirement: Account continuity

The client SHALL verify the active account and local endpoint against the legacy marker before adoption and the database pin and role after adoption. It SHALL preserve canonical owner pins and verify pending consent and linked authorisation against the actual local device. It SHALL reject missing credentials, corrupt pins and inconsistent evidence without automatic replacement.

#### Scenario: Lost or changed credential

- **WHEN** a pin exists and the device key is missing, the owner profile's account key is missing or the active identity disagrees with the pin
- **THEN** startup fails before creating a replacement or changing the pin

#### Scenario: Corrupt marker

- **WHEN** the stored identifier, pending request or linked authorisation is truncated, malformed or noncanonical
- **THEN** startup reports a verification error without disclosing its contents

#### Scenario: Interrupted initialisation

- **WHEN** the account secret was saved during initial creation but no pin was installed and there is no conflicting signed history or evidence of prior adoption
- **THEN** the next launch establishes the pin from the same credential and device

#### Scenario: Missing marker with residual authority

- **WHEN** account.npub is missing before adoption but friends.json or roster.json exists
- **THEN** startup refuses to initialise a replacement identity or inherit those permissions

#### Scenario: Pending consent survives migration

- **WHEN** a pending profile is migrated
- **THEN** a repeat request for the same owner and device returns the identical signed consent
- **AND** ordinary bootstrap and signing remain blocked until a valid link completes

#### Scenario: Linked account survives migration

- **WHEN** a linked secondary with local contact decisions is migrated
- **THEN** it retains its owner pin and secondary authorisation without using a local account signer
- **AND** it preserves local permissions and rejects an invalid or stale replacement roster

### Requirement: Public identity display

The client SHALL expose the full lowercase NIP-19 npub without revealing secret material. The TUI SHALL identify the local installation by its role within that account.

#### Scenario: Offline inspection

- **WHEN** the user runs `rathole account` successfully
- **THEN** stdout contains only the npub followed by a newline and neither chat nor the TUI starts

#### Scenario: TUI identification

- **WHEN** the user views their own identity in the TUI
- **THEN** they can read their full account npub and primary or linked role without seeing an Iroh identifier

### Requirement: Retained owner evidence

Every owner bootstrap SHALL verify any retained roster as bounded canonical signed evidence for the pinned account and local primary endpoint before releasing the identity.

#### Scenario: Invalid owner state

- **WHEN** a CLI operation or TUI startup encounters an unreadable, malformed, invalidly signed or mismatched owner roster
- **THEN** bootstrap reports a roster error without exposing its contents, displaying an identity, changing permissions or replacing evidence

#### Scenario: No current invitation

- **WHEN** an otherwise consistent owner has no roster or the verified roster's import window has expired
- **THEN** bootstrap succeeds and any retained revision and withdrawals remain available for renewal

### Requirement: Account output failure

The account command SHALL report write and flush errors without panicking or repeating bootstrap.

#### Scenario: Closed account pipe

- **WHEN** the output stream fails after bootstrap
- **THEN** the command exits unsuccessfully with an output error and the account remains available on restart

### Requirement: Private TUI setup

The first TUI launch without a local name SHALL offer offline name entry with private continuation as the default and a visible way to skip. A local name SHALL convey neither a verified address nor searchability and SHALL stay out of public events, sharing and chat frames. Setup SHALL explain that publishing a separate public draft requires explicit approval in Publish profile.

#### Scenario: Clean launch offline

- **WHEN** a new owner starts the TUI with Nostr unavailable
- **THEN** setup offers a display name with public discovery off and explains the name stays on this device
- **AND** continuing privately saves the name, uses no Nostr service and retains the account and name on restart

#### Scenario: Skip or opt in

- **WHEN** a user dismisses setup on an unnamed profile
- **THEN** chat remains accessible and Profile offers name entry without changing permissions or publication decisions
- **AND** a primary choosing publication review during setup proceeds after a successful local save to the same Publish profile choices available from Profile with no implied consent

#### Scenario: Linked setup

- **WHEN** a linked user saves a local name or skips setup and opens Profile
- **THEN** the user can inspect the role, local name and full account key offline under Accessible account profile
- **AND** setup and Profile explain who can publish without presenting owner controls or implying that publication is off on the primary

#### Scenario: Invalid edit or persistence failure

- **WHEN** an invalid name is entered or a save fails
- **THEN** the TUI reports the problem without echoing rejected data, never claims an unverified save and initiates no publication

### Requirement: Accessible account profile

The TUI SHALL offer keyboard access to Profile, the full account npub, device role, local name editing and permitted sharing and publication actions. Profile and its associated prompts, notifications and clipboard outputs SHALL expose no raw transport IDs, keys other than public account identifiers, or unsafe control sequences.

#### Scenario: Narrow review

- **WHEN** the user navigates Profile by keyboard on a narrow terminal
- **THEN** the full key, exact URLs, warnings and controls remain reachable by wrapping or scrolling, or confirmation is blocked behind a resize prompt
- **AND** leaving Profile restores prior focus and keeps the conversation and draft intact

#### Scenario: Linked account

- **WHEN** a linked user opens Profile
- **THEN** it shows the owner's npub, identifies the linked role and allows local naming and sharing
- **AND** it explains that the primary controls publication without claiming knowledge of its remote status or enabling owner actions

### Requirement: Interactive transport identity privacy

The interactive client SHALL keep local and remote Iroh identities, including shortened forms, out of application-generated terminal output and clipboard actions from startup through exit. It SHALL preserve intentional user content under the existing validation and terminal safety rules.

#### Scenario: Navigation and resizing

- **WHEN** a user navigates setup, Profile, friends, chat, details, settings, menus, prompts or help at normal or narrow widths
- **THEN** no frame, footer, notification or overlay presents an endpoint identifier or offers manual peer entry or device identity copying
- **AND** Add friend accepts supported public account identifiers and safe public name queries under Private friend input classification, rejecting endpoint input without echo, network dispatch or permission changes

#### Scenario: Copy and share

- **WHEN** a user invokes an identity copy or sharing action by any binding
- **THEN** the only possible writes are the intended account's bare npub or an explicitly reviewed nprofile under Profile clipboard actions
- **AND** no action substitutes a device identity when the account is unavailable or copying fails

#### Scenario: Interactive failure

- **WHEN** bootstrap, recovery, submission, contact changes, discovery, settings, clipboard or shutdown fails with endpoint details in the underlying error
- **THEN** the terminal identifies the failed operation and observed cause safely without reproducing the endpoint, even outside the alternate screen
- **AND** direct-only disclosure and recovery instructions remain available when applicable

#### Scenario: User text

- **WHEN** an accepted message, draft or valid local name happens to contain peer-shaped text
- **THEN** ordinary text rendering preserves it without treating it as a contact identifier or granting access
