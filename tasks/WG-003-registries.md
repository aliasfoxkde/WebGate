# WG-003 — Provider/connector registries and fake adapters

Priority: P0 · Status: done · Depends on WG-002.

## Scope

Implement provider and connector registries with discovery, and fake adapters for deterministic testing.

## Work

- Provider registry with `register`, `get`, `list`, `find_for_model` methods.
- Connector registry with `register`, `get`, `list` methods.
- Fake adapters for testing (FakeProvider, FakeConnector, FakeHttp, FakeRunner).
- Model routing convention: provider ID is the model prefix before the first colon.

## Acceptance

- Registries support registration, lookup, and listing.
- Fake adapters enable deterministic testing without external dependencies.
- Tests cover registration, lookup, and model routing.

## Implementation

- `crates/webgate-providers/src/lib.rs`: ProviderRegistry, ProviderAdapter trait.
- `crates/webgate-connectors/src/lib.rs`: ConnectorRegistry, SourceConnector trait.
- Tests in each crate cover registry operations and fake adapter behavior.