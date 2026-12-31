## MODIFIED Requirements

### Requirement: Public identity display

The client SHALL expose the full lowercase NIP-19 npub without revealing secret material. The TUI SHALL identify the local installation by its role within that account.

#### Scenario: Offline inspection

- **WHEN** the user runs `rathole account` successfully
- **THEN** stdout contains only the npub followed by a newline and neither chat nor the TUI starts

#### Scenario: TUI identification

- **WHEN** the user views their own identity in the TUI
- **THEN** they can read their full account npub and primary or linked role without seeing an Iroh identifier

## ADDED Requirements

### Requirement: Interactive transport identity privacy

The interactive client SHALL keep local and remote Iroh identities, including shortened forms, out of application-generated terminal output and clipboard actions from startup through exit. It SHALL preserve intentional user content under the existing validation and terminal safety rules.

#### Scenario: Navigation and resizing

- **WHEN** a user navigates setup, Profile, friends, chat, details, settings, menus, prompts or help at normal or narrow widths
- **THEN** no frame, footer, notification or overlay presents an endpoint identifier or offers manual peer entry or device identity copying
- **AND** Add friend accepts only supported public account identifiers and rejects an endpoint without echoing it or changing permissions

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
