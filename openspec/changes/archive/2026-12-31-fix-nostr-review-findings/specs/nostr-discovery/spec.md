## ADDED Requirements

### Requirement: Relay URL credentials

Every discovery command SHALL reject credentials including empty userinfo in the relay authority and permit literal at signs in otherwise valid paths and queries.

#### Scenario: Relay routing data

- **WHEN** the relay is `wss://relay.example/@alice` or `ws://127.0.0.1/?name=a@b`
- **THEN** the client accepts the URL with the supplied path or query

#### Scenario: Embedded userinfo

- **WHEN** the URL contains userinfo such as `wss://@relay.example` or `wss://user:pass@relay.example/@alice`
- **THEN** validation fails before connection without echoing credentials
