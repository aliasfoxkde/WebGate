# WG-010 — Crawl4AI self-hosted sidecar adapter

Priority: P1 · Status: done · Depends on WG-002 and WG-004.

Implement the WebGate crawler trait over Crawl4AI's self-hosted HTTP API: bounded Markdown/HTML scrape, crawl, structured extraction, screenshot, and PDF where supported by the pinned version.

Use bearer auth, timeouts, response-size limits, cancellation semantics, and normalized errors. Add an example compose service bound to loopback.

Non-goals: Crawl4AI Cloud dependency, embedded Python, copied Crawl4AI source, stealth/evasion, implicit external LLM calls.

Acceptance: disabled when not configured; doctor reports status; fake HTTP tests cover auth/success/rate limits/errors/timeouts/malformed data; outputs normalize to evidence/artifacts; attribution preserved.

## Implementation

`webgate-connectors/crawl4ai.rs` sidecar adapter (bearer auth, timeouts, size limits, normalized errors); runtime integration; `/v1/crawl` endpoint; disabled when `WEBGATE_CRAWL4AI_URL` unset; doctor reports status.
