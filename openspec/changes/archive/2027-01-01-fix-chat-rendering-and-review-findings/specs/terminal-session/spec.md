## ADDED Requirements

### Requirement: Chat cell geometry and context selection

The terminal SHALL measure chat cards with the rendered word wrapping, crop drafts at grapheme boundaries, keep a fitting cursor visible and wrap context selection without narrowing indices.

#### Scenario: Wide text
- **WHEN** a wide body wraps and the card fits
- **THEN** the metadata remains visible below the body

#### Scenario: Draft overflow
- **WHEN** a draft exceeds the available cells
- **THEN** the insert window reserves space for the cursor and normal mode shows the fitting suffix

#### Scenario: Menu boundary
- **WHEN** the selection moves up from the first item
- **THEN** the last item is selected
