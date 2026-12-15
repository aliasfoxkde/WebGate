# WG-007 - Lightpanda fetch adapter

Priority: P1 · Status: done · Depends on WG-002 and WG-004.

Implement a lightweight browser fetch adapter using Lightpanda for compatible public retrieval. Lightpanda is capability-gated and used for public web content retrieval without authentication requirements.

Acceptance:
- Capability gating: disabled adapter reports `BackendNotConfigured` instead of spawning.
- Fetch adapter drives the documented `lightpanda fetch` CLI through the typed `ProcessRunner` seam.
- Only http(s) URLs accepted; deeper SSRF checks belong to the retrieval orchestrator.
- Timeout and output limits enforced via `ProcessRequest`.
- Tests cover successful fetch, non-http rejection, engine failure surfacing, and capability gating.
- No authentication or profile persistence required.

## Implementation

`webgate-browser/src/lightpanda.rs` implements the capability-gated Lightpanda fetch adapter (http(s) URL validation, timeout/output limits via `ProcessRequest`, honest surfacing of engine failures) returning raw HTML in `FetchedPage`; fake-process tests cover fetch, non-http rejection, engine failure, output capping, and capability gating. No auth or profile persistence. The adapter is fetch-only and intentionally does not implement the session-based `BrowserBackend` trait; Lightpanda is used for stateless public retrieval, while interactive sessions go through the agent-browser supervisor.