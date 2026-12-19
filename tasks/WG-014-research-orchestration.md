# WG-014 — Research orchestration and evidence export

Priority: P1 · Status: done · Depends on WG-010, WG-011, WG-012.

## Scope

Implement multi-source research orchestration and evidence export.

## Work

- Research orchestrator that queries multiple connectors and aggregates evidence.
- Evidence normalization and deduplication across sources.
- Research job submission and status tracking via durable jobs API.
- Evidence export in normalized format with citations.

## Acceptance

- Research job retrieves from multiple connector classes and returns cited normalized records.
- Evidence is deduplicated across sources.
- Research jobs are durable and trackable.
- Tests cover multi-source research, deduplication, and job tracking.

## Implementation

- `crates/webgate-runtime/src/orchestrator.rs`: research, fetch_evidence, fetch_web methods.
- `crates/webgate-api/src/lib.rs`: /v1/research endpoint.
- Tests cover research orchestration and evidence normalization.