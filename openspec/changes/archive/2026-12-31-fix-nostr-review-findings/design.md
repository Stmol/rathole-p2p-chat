# Design

## Context

Only listing and issuance currently load the owner roster. Other paths consume the same bootstrapped identity. Offline mutations hold the profile lock while account inspection takes the shorter identity lock. Discovery already handles some output failures explicitly.

## Goals / Non-Goals

Keep one verified snapshot per bootstrap. Preserve linked and pending role rules, import freshness checks, successful output and profile locking. No data migration, network retries or new CLI options.

## Decisions

- Move the bounded reader and account/primary comparison into account storage. Attach the optional verified evidence to owner authority and reuse it in listing and issuance. Per-command checks would miss consumers and allow repeated reads of different revisions. Keep clock rollback checks at issuance.
- Use fallible locked writers with explicit flush and operation context, following invitation acceptance. Include the completed action after persistence, including pending consent before reporting the device ID. Ignoring broken pipes would conceal incomplete output.
- Check raw authority delimiters before path or query alongside parsed URL checks. Parsed credentials alone can lose an empty userinfo delimiter. Reject ambiguous empty authority forms that a URL parser could normalise into a credential-bearing host. Preserve scheme, host, port, fragment, whitespace, backslash and loopback restrictions.

## Risks / Trade-offs

- Added verification at startup → bound reads by the existing event limit and verify once per bootstrap.
- Snapshot reuse after mutation → keep issuance scoped to one locked command and bootstrap again for subsequent operations.
- Partial output after durable writes → preserve committed state and identify it in errors without echoing input or secrets.

## Migration Plan

Deploy without rewriting profile data. Invalid retained evidence blocks owner startup and requires investigation. Rolling back the binary preserves the formats but removes these checks.
