# WG-001 — Make the Rust scaffold compile and CI green

Priority: P0 · Status: done · Scope: first executable vertical slice.

## Work

- Review workspace manifests and crate dependency direction.
- Implement minimal API server and CLI startup.
- Provide GET /health, GET /v1/models, POST /v1/chat/completions.
- Return OpenAI-shaped 503 provider_not_configured until an adapter is registered.
- Add route tests for status and JSON shapes.
- Run fmt, Clippy with warnings denied, and workspace tests; fix CI.

## Non-goals

No live provider, browser runtime, external credentials, account-based tests, or fabricated completion responses.

## Acceptance

- cargo fmt --all -- --check passes.
- cargo clippy --workspace --all-targets -- -D warnings passes.
- cargo test --workspace passes.
- cargo run -p webgate-cli -- serve starts on loopback.
- Health/models return valid JSON; chat returns a clear provider-not-configured error without panic.

## Implementation

Workspace compiles; `/health`, `/v1/models`, `/v1/chat/completions` route-tested; fmt/clippy/tests green in CI. See PR #10 (feature/wg-006-018-implementation).
