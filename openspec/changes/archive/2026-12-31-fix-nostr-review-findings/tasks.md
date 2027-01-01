# Tasks

## 1. Owner bootstrap

- [x] 1.1 Centralise bounded roster verification in account storage and reuse the verified evidence for listing and issuance. Test account and primary mismatches, missing and expired evidence, corruption and renewal.
- [x] 1.2 Exercise account inspection and invitation acceptance with invalid retained state, verify no new permissions, check the TUI bootstrap path and document startup behavior in development guidance and the changelog.

## 2. Command output

- [x] 2.1 Make account, invitation creation and all device reports fallible through flush. Exercise broken output and confirm normal output stays compatible.
- [x] 2.2 Identify completed actions on report failure. Verify pending, linked and signed state after failures using disposable profiles and document recovery and errors in user guidance and the changelog.

## 3. Relay URLs

- [x] 3.1 Scope credential rejection to authority. Test path and query at signs, empty and populated userinfo, malformed authorities and existing relay restrictions. Update relay guidance and the changelog with accepted examples.

## 4. Integration

- [x] 4.1 Review the diff for security, compatibility and consistency, run the three documented Rust checks and verify strict OpenSpec validation and task progress.

## Workflow follow-up

- Sync all four capability deltas, archive the completed change and repeat strict validation.
