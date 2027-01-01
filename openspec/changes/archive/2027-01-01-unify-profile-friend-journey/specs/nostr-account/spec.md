# Spec Delta

## MODIFIED Requirements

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
