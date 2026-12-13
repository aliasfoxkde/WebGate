# WG-015 — First-party MCP server

Priority: P1 · Status: done · Depends on WG-003, WG-006, WG-011.

Implement webgate mcp over stdio first, then Streamable HTTP. Expose read-only discovery/search/fetch/scrape/job tools before provider submissions.

Use strict JSON schemas, side-effect descriptions, output limits, cancellation/progress, and same authorization/SSRF/rate policy as HTTP.

Acceptance: MCP initialize/tool listing works; only configured capabilities appear; fake connector tests pass; provider submissions require policy checks; HTTP and MCP share operation contracts/errors/audit trace.

## Implementation

`webgate-mcp`: stdio + Streamable HTTP transports with bearer auth; read-only discovery/search/fetch/crawl tools; provider submissions policy-gated; shared egress policy; audit trace on every tool call.
