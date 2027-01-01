## Why

GitHub stable rejects the deprecated atomic fetch_update name. Its replacement is unstable on the required Rust 1.91 toolchain. The withdrawal test assumes ephemeral port allocation order.

## What Changes

Use compare_exchange_weak with the existing orderings and bounds. Assert per-relay status by identity in the two-relay test.

## Impact

No changes to protocol, MSRV, authorization, queue limits or CI gates.
