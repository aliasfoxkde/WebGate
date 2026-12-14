# WG-022 - Multi-user identity/session isolation

Priority: P2. Status: done.

Scope: owner-scoped access to the session store so one identity cannot read,
list, or remove another identity's browser/provider sessions.

- `SessionStore::get_for_owner`, `remove_for_owner`, `list_for_owner`:
  owner-filtered access; cross-owner reads and removals return `None`.
- Unfiltered `get`/`remove`/`list` remain for operator-level tooling.

## Acceptance

- [x] `cargo fmt --all -- --check` passes.
- [x] `cargo clippy -p webgate-runtime --all-targets -- -D warnings` passes.
- [x] `cargo test -p webgate-runtime` passes (30 tests).
- [x] Cross-owner `get_for_owner`/`remove_for_owner` return `None`.
- [x] `list_for_owner` returns only the owner's sessions.

## Non-goals

- Per-token identity mapping (single shared bearer token today; scopes exist).
- Cross-process session coordination.