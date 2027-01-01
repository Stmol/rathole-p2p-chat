# Proposal

## Why

The same publication review has three entry labels, and a friend who cannot find a newly published name gets little guidance on what to try next. A contact can appear under a familiar name in chat but only as a number in a warning or confirmation.

## What Changes

- Make continuing privately the clear default at first launch. Use one **Publish profile** action for initial publication, updates and renewal, with separate name and device decisions and outcomes. Keep linked inspection local and honest about unavailable owner status.
- Explain how to choose a public name destination for an index and a separate device destination for direct lookup. Distinguish relay receipt, search visibility and chat access.
- Reflect withdrawn publication approvals immediately after an owner lookup and enforce the existing replay restriction after all approved destinations have been disabled.
- Keep one **Add friend** field. Identify the detected method and recipients before sending, explain how to use a trusted ID or address when name search fails, and make the optional private alias easy to find without interrupting approval.
- Use the existing contact label policy in notifications and confirmations as well as chat and details. Keep namesakes distinguishable and full account keys accessible at narrow widths without exposing transport identities.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-account` clarifies private setup and the identity boundary for safe name input.
- `nostr-discovery` connects publication choices, results and friend lookup through consistent TUI guidance.
- `contact-identity` extends contact presentation to notices and confirmations, including compact views.

## Impact

Stage 16 builds on the stage 12–14 services and the stage 15 `search-nostr-profile-names` change. It affects TUI forms, contact presentation, the typed session-to-TUI notices and previews, tests and user documentation. Existing consent, signing, approval, storage and transport rules remain in force. No new dependency, relay default, network operation, CLI, environment, contacts format or wire change is proposed.
