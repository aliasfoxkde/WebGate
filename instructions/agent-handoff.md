# Implementation handoff — WebGate

Build systematically from the current repository. End state: standalone optimized Rust service and CLI callable by Amortyx or directly over OpenAI-compatible HTTP, CLI, and MCP.

## First assignment

Start with WG-001, then continue through P0 tasks. Do not stop after planning. Implement the first working vertical slice, deterministic tests, and a green CI pipeline.

## Architecture

- Rust workspace/binary is the control plane.
- agent-browser is the first browser automation interface, supervised through documented commands.
- Lightpanda is the lightweight browser for compatible public retrieval.
- Chromium is the authenticated compatibility fallback.
- WTAgent informs provider adapter architecture: send/response semantics, message correlation, recovery, usage-limit detection, and artifact handling.
- Crawl4AI is an optional self-hosted Python/Docker sidecar for deep crawling/extraction; never embed it in Cargo.
- GitHub, RSS, Reddit, and X are independent read-oriented connectors, using authorized APIs.
- WebGate owns a first-party MCP facade over the same runtime.
- Local inference is the default synthesis path; external models are opt-in specialists.

## Order

1. WG-001 to WG-005: compile, domain contracts, registries, scheduler, durable jobs/recovery.
2. WG-006 to WG-009: browser supervisor, Lightpanda retrieval, OpenAI chat/SSE, web-chat adapters.
3. WG-010 to WG-014: Crawl4AI, evidence model, sources, research workflow.
4. WG-015 and WG-016: MCP and security/API hardening.
5. WG-017 and WG-018: image artifacts and deployment/release packaging.

## Definition of done

A task is done only when acceptance criteria pass, tests exist, docs are updated, CI is green, and implementation/PR references are recorded. Mocked tests do not prove that a real provider integration works.
