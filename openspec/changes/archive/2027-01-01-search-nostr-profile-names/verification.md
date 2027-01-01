# Verification

## Route evidence

The read-only Ditto check using the search implementation found 20
authenticated matching profiles for each of Bob, Alice, Александр and
Алиса with matching EOSE. A random control found none.

The preceding two-client publication experiment used two isolated
loopback WebSocket relays. An event published only to A was absent
from B during observation. After explicit publication of the name to B,
kind 0 search with limit 20 returned the exact event ID for both Latin
and Cyrillic names. Two renames per account retained the previous handle
and yielded the new event IDs. The roster was checked separately on A.
The relays recorded 10 EVENTs, 10 OKs and 76 completed requests, including
24 text searches. No external publication took place. Primal-to-Ditto
replication, public indexing delays and Ditto write access remain unverified.

## Interactive checks

Two isolated terminal clients used two loopback WebSocket relays with
external connections blocked. Six unsafe inputs produced zero requests.
Mixed-case Cyrillic paste and Latin typing stayed masked before submission.
All index options started unchecked. Each confirmed search sent one kind 0
request with limit 20 to the chosen operator. Browsing left SQLite unchanged.
After separate confirmation the client fetched kind 0 and kind 32187 for
the chosen account from both ordinary relays. A missing roster prevented
approval. A rename between search and recheck displayed the current name
and a warning.

An early approval key and the comparison action alone granted no access.
Esc after comparison discarded the decision. Repeating the search by
the original handle found the renamed profile and required independent
full-key comparison and fresh approval. Both clients retained one grant
each across restart. Settings remained unchanged. No test query or dummy
secret appeared in client logs or databases.

## Review and regression coverage

The targeted friend, lookup and discovery suites passed 41 tests with
loopback access. Review added checks for embedded base32 endpoints,
Unicode simple case folding including Greek final sigma, literal search
punctuation and ambiguous relay errors. A stale record deliberately
sorts first in the merged-limit test so truncation cannot conceal it.
Additional cases cover two namesakes, mismatched and pinned confirmation,
separate index and roster recipients, insufficient evidence capacity,
disabled index settings and daily refresh yielding to foreground browsing.
Independent follow-up review confirmed all four fixes and reported no
additional findings.

## Repository checks

- `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` passed.
- `cargo test --locked --all-targets --all-features` passed 537 tests across seven targets.
- `git diff --check` passed. Strict OpenSpec validation passed all 14 active items before sync, including the next stage's proposal.
