# WG-026 - Ladybird/Obscura optional backends

Priority: P2. Status: done.

Scope: capability-gated fetch adapters for the optional Ladybird and Obscura
browser backends, driven through the same typed subprocess seam as Lightpanda.

- `OptionalEngineFetchAdapter` with `OptionalEngine::{Ladybird, Obscura}`.
- Disabled by default; reports `BackendNotConfigured` instead of spawning.
- http(s)-only URL validation; engine failures surfaced honestly.
- Reuses `FetchedPage` from the Lightpanda adapter.

## Acceptance

- [x] `cargo fmt --all -- --check` passes.
- [x] `cargo clippy -p webgate-browser --all-targets -- -D warnings` passes.
- [x] `cargo test -p webgate-browser` passes (29 tests).
- [x] Disabled adapter reports `BackendNotConfigured` without spawning.
- [x] Ladybird/Obscura drive their own default executables.
- [x] Non-http URLs rejected; engine failures surfaced as `Upstream`.

## Non-goals

- Application-compatibility guarantees (protocol compatibility only).
- Making these engines required runtime dependencies.