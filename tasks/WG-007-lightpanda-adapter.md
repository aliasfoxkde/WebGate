# WG-007 - Lightpanda fetch adapter

Priority: P1 · Status: planned · Depends on WG-002 and WG-004.

Implement a lightweight browser fetch adapter using Lightpanda for compatible public retrieval. Lightpanda is capability-gated and used for public web content retrieval without authentication requirements.

Acceptance:
- Lightpanda binary discovery and version checks.
- Fetch adapter implements BrowserBackend trait.
- Capability checks ensure Lightpanda supports required features.
- Timeout and output limits enforced.
- Tests cover successful fetch, timeout, and capability gating.
- No authentication or profile persistence required.