# WG-019 - Image artifacts, async jobs API, token scopes, and retrieval cache

Priority: P2. Status: done.

Scope: Phase 5 extensions that build on the hardened runtime without new external
dependencies:

- Core image contracts: `ImageGenerationRequest`/`ImageGenerationReply` and an
  optional `generate_image` capability on the provider trait.
- Artifact store: validated filenames (no traversal), size caps, SHA-256 hashes,
  retention pruning by age and total size, async API.
- Runtime: bounded TTL cache for idempotent retrieval results; orchestrator
  `POST /v1/jobs` async submission with durable job records; image generation
  routed through the provider registry.
- API: read/write token scopes (`WEBGATE_API_TOKEN_SCOPES`), artifact
  upload/download/delete routes, jobs list/submit/get routes,
  `/v1/images/generations`.
- CLI: artifact root/retention/size config, cache TTL/size env vars, scope env
  wiring.

## Acceptance

- [x] `cargo fmt --all -- --check` passes.
- [x] `cargo clippy --workspace --all-targets -- -D warnings` passes.
- [x] `cargo test --workspace` passes.
- [x] Artifact store rejects traversal and oversize uploads; retention prunes.
- [x] Jobs API accepts async submissions and returns durable job records.
- [x] Scopes: read-only token gets 403 on mutating routes.
- [x] Cache serves repeated idempotent fetches within TTL.

## Non-goals

- Real image provider integrations (contract only; adapters opt-in).
- Multi-user identity isolation (separate task).
- Vector/search index backends.