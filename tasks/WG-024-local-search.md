# WG-024 - Optional local search/vector index

Priority: P2. Status: done.

Scope: lightweight in-memory search index over evidence records for
local-first retrieval without external vector databases.

- `LocalSearchIndex`: keyword search (case-insensitive substring match on
  title and markdown), ranked by relevance (title match > body match).
- `upsert`, `remove`, `search`, `len`, `is_empty` API.

## Acceptance

- [x] `cargo fmt --all -- --check` passes.
- [x] `cargo clippy -p webgate-connectors --all-targets -- -D warnings` passes.
- [x] `cargo test -p webgate-connectors` passes (27 tests).
- [x] Title matches rank before body matches.
- [x] Upsert replaces by `evidence_id`; remove returns true if removed.

## Non-goals

- Vector embeddings or semantic search (keyword-only for now).
- Persistence (in-memory only; rebuild from evidence store on restart).
- Distributed index or cross-process coordination.