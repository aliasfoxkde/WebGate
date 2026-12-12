# Development guide

## Toolchain

- Stable Rust toolchain, edition 2024.
- Cargo, rustfmt, Clippy.
- Optional for integration work: Docker/Podman, agent-browser, Lightpanda, Crawl4AI self-hosted service.

## Quality gates

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace --release
```

## Architecture rules

- Keep crate responsibilities narrow and dependencies pointing inward.
- No Axum/HTTP types in core domain contracts.
- No browser-specific code in provider adapters.
- No provider-specific behavior in API handlers.
- No Python dependency in the Rust core workspace. Python runtimes such as Crawl4AI run as optional sidecars.
- No heavyweight dependency without an ADR and rationale.
- Prefer typed request/result structs; preserve raw upstream data only in explicit extension maps.
- Bound untrusted inputs and external operations.

## Feature delivery

1. Update/create an atomic task in `tasks/`.
2. Define public contract and failure semantics.
3. Implement the smallest vertical slice.
4. Add unit tests and deterministic fake-adapter tests.
5. Add opt-in integration tests for real runtimes.
6. Update API, operations, security, and compatibility docs.
7. Update roadmap status only after code and tests exist.

## Testing policy

Default CI must not require external accounts, API keys, live provider quotas, or third-party browser services. Use deterministic fakes and fixtures for core tests. Real-provider smoke tests are manual/opt-in and never run on every PR.

## Performance

Optimize release builds using thin LTO, one codegen unit, and symbol stripping; profile before micro-optimizing. Prefer bounded queues/backpressure to unbounded task spawning. Use structured cancellation. Do not block Tokio executor threads. Measure browser process RSS separately from WebGate RSS.
