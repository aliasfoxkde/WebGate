# Architecture decision records

## ADR-001 — Rust-first modular monolith
**Status:** Accepted

The API, routing, orchestration, registries, MCP facade, and CLI are Rust. Start as one deployable binary with narrow crates. External browser/crawler runtimes remain separate processes/containers.

## ADR-002 — agent-browser as first browser-control interface
**Status:** Accepted

Use the documented agent-browser CLI/daemon interface, not copied implementation or private daemon APIs. Wrap it in a generic browser capability contract.

## ADR-003 — Lightpanda for compatible public retrieval; Chromium for authenticated compatibility
**Status:** Accepted

Select engines by declared capabilities. Lightpanda provides a lightweight retrieval path; persistent Chromium handles complex authenticated sites until lighter engines are proven compatible.

## ADR-004 — Crawl4AI as optional self-hosted sidecar
**Status:** Accepted

Use Crawl4AI's self-hosted HTTP API behind WebGate's crawler trait. Keep it outside Cargo and do not require Crawl4AI Cloud.

## ADR-005 — First-party MCP facade
**Status:** Accepted

Expose WebGate-owned MCP tools over the common runtime. Crawl4AI's own MCP surface is optional and not the default catalogue.

## ADR-006 — Retrieval and synthesis are separate
**Status:** Accepted

Connectors return normalized cited evidence. Synthesis is explicit and preferably uses local inference.

## ADR-007 — Conservative remote retry semantics
**Status:** Accepted

Never automatically replay a provider submission whose remote completion is unknown. Retry only safe, bounded, idempotent retrieval operations.
