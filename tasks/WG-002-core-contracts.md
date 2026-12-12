# WG-002 — Core domain and capability contracts

Priority: P0 · Status: done · Depends on WG-001.

Define typed provider, connector, model capability, browser capability, normalized evidence, artifact, job, session, and operation outcome types. Outcomes must distinguish accepted, submitted, streaming, completed, failed-before-submit, failed, canceled, and completion-unknown.

Acceptance:
- Core has no Axum, Playwright, Python, or browser implementation dependencies.
- Connector/provider capabilities are explicit.
- Evidence records retain source URL/ID, retrieval and publication timestamps, hashes, citations, and metadata.
- Errors expose retry safety and possible remote submission.
- Serde contracts have tests.

## Implementation

`webgate-core` defines typed provider/connector/browser/job/evidence/artifact/session/operation-outcome contracts with serde tests; no Axum/Playwright/Python dependencies.
