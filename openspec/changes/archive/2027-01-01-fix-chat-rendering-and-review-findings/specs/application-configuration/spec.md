## ADDED Requirements

### Requirement: Trace filter environment encoding

The application SHALL use the default trace filter only when RATHOLE_TRACE_FILTER is absent and reject non-Unicode values at startup.

#### Scenario: Invalid encoding
- **WHEN** the supplied filter cannot be represented as Unicode
- **THEN** startup returns InvalidInput naming the variable without printing its value
