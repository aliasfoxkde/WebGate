# Atomic task index

Complete tasks in dependency order. Each task should be assigned independently and updated with implementation/PR links.

| ID | Priority | Task | Dependencies |
|---|---|---|---|
| WG-001 | P0 | Make Rust scaffold compile and CI green | — |
| WG-002 | P0 | Core domain and capability contracts | WG-001 |
| WG-003 | P0 | Provider/connector registries and fake adapters | WG-002 |
| WG-004 | P0 | Scheduler, cancellation, timeouts, circuit state | WG-003 |
| WG-005 | P0 | Durable jobs/sessions and recovery state machine | WG-004 |
| WG-006 | P1 | agent-browser supervisor and sessions | WG-002, WG-004 |
| WG-007 | P1 | Lightpanda fetch adapter | WG-002, WG-004 |
| WG-008 | P1 | OpenAI chat and SSE | WG-003, WG-004 |
| WG-009 | P1 | Generic and provider-specific web-chat adapters | WG-006, WG-008 |
| WG-010 | P1 | Crawl4AI self-hosted sidecar adapter | WG-002, WG-004 |
| WG-011 | P1 | Normalized evidence and citation model | WG-002 |
| WG-012 | P1 | GitHub and RSS connectors | WG-011 |
| WG-013 | P2 | Reddit and X authorized API connectors | WG-011 |
| WG-014 | P1 | Research orchestration and evidence export | WG-010, WG-011, WG-012 |
| WG-015 | P1 | First-party MCP stdio/HTTP tools | WG-003, WG-006, WG-011 |
| WG-016 | P1 | Auth, SSRF, audit, retention and deployment hardening | WG-008, WG-014 |
| WG-017 | P2 | Image generation and artifact workflow | WG-005, WG-009 |
| WG-018 | P2 | systemd, Docker and release packaging | WG-001, WG-016 |
| WG-019 | P2 | Image artifacts, async jobs API, scopes, retrieval cache | WG-005, WG-016 |
| WG-020 | P2 | Workload budgets and adaptive concurrency | WG-004, WG-019 |
| WG-022 | P2 | Multi-user identity/session isolation | WG-016 |
| WG-023 | P2 | Reproducible multi-platform releases and containers | WG-018 |
| WG-024 | P2 | Optional local search/vector index | WG-011 |
| WG-026 | P2 | Ladybird/Obscura optional backends | WG-007 |

Use `tasks/WG-NNN-*.md` for scope, exclusions, acceptance criteria, tests, and documentation changes.

## GitHub implementation issues

- [WG-001 — Rust scaffold and CI](https://github.com/aliasfoxkde/WebGate/issues/2)
- [WG-002–WG-005 — Runtime contracts and recovery](https://github.com/aliasfoxkde/WebGate/issues/3)
- [WG-006 — Browser supervisor](https://github.com/aliasfoxkde/WebGate/issues/4)
- [WG-007–WG-009 — Lightpanda, OpenAI API, provider adapters](https://github.com/aliasfoxkde/WebGate/issues/5)
- [WG-010 — Crawl4AI adapter](https://github.com/aliasfoxkde/WebGate/issues/6)
- [WG-011–WG-014 — Evidence, connectors, research](https://github.com/aliasfoxkde/WebGate/issues/7)
- [WG-015 — MCP server](https://github.com/aliasfoxkde/WebGate/issues/8)
- [WG-016–WG-018 — Security, media, deployment](https://github.com/aliasfoxkde/WebGate/issues/9)
