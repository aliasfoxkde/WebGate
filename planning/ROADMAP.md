# WebGate roadmap

Statuses: planned, in_progress, blocked, done. Update only when implementation and tests support the status.

## Phase 0 — Repository foundation

- [x] Greenfield architecture and crate boundaries.
- [x] Upstream review and licensing boundaries.
- [x] Local-first, recovery, evidence, security, crawler, and MCP decisions.
- [x] Rust workspace/API/CLI scaffold.
- [x] CI workflow.
- [ ] First CI run green; fix compile/lint issues.

Exit: reproducible quality gates; one binary starts; health/model routes work; chat returns provider-not-configured rather than fabricated completions.

## Phase 1 — Runtime contracts

- [ ] Typed provider, connector, browser, job, evidence, artifact, and capability models.
- [ ] Provider/connector registries and discovery.
- [ ] Bounded scheduler, per-backend concurrency, cancellation, timeouts, circuit states.
- [ ] Durable job/session persistence.
- [ ] Idempotency and conservative remote submission recovery.
- [ ] Config validation and doctor.

Exit: fake adapters exercise routing, jobs, cancellation, recovery without external accounts.

## Phase 2 — Browser and web-chat providers

- [ ] agent-browser discovery, version check, supervised sessions, typed command interface.
- [ ] Browser engine capability declarations and session ownership.
- [ ] Lightpanda fetch/Markdown adapter.
- [ ] Chromium persistent profiles for authenticated provider sessions.
- [ ] Generic selector-based adapter for simple web chats.
- [ ] Provider-specific send correlation/completion detection.
- [ ] Initial ChatGPT and Gemini adapters; then Claude, DeepSeek, Grok, Kimi, GLM as independently tested adapters.
- [ ] Image provider and artifact validation contracts.

Exit: one provider handles streaming/non-streaming requests with session isolation, quota detection, and safe recovery.

## Phase 3 — Scraping and research

- [ ] Canonical evidence model, citation IDs, source timestamps, deduplication.
- [ ] Lightpanda one-shot public page fetch.
- [ ] Crawl4AI HTTP sidecar for bounded scrape/crawl/extract.
- [ ] GitHub API connector.
- [ ] RSS/Atom connector.
- [ ] Reddit connector via authorized API.
- [ ] X connector via operator-authorized API.
- [ ] Multi-source research jobs and evidence export.
- [ ] Screenshot/PDF/image/raw-page artifact storage.

Exit: research job retrieves from two connector classes and returns cited normalized records independently of synthesis.

## Phase 4 — MCP and production hardening

- [ ] OpenAI chat compatibility and SSE tests.
- [ ] Model/provider/connector discovery.
- [ ] Async research/image/crawl endpoints.
- [ ] Native MCP stdio tools on shared runtime.
- [ ] MCP Streamable HTTP with authentication.
- [ ] Auth, scopes, audit, SSRF, upload/download and retention controls.
- [ ] Metrics, readiness, tracing, redacted logs.
- [ ] systemd and Docker deployment examples.

Exit: independently managed service behind Amortyx or direct local clients.

## Phase 5 — Optimization and extensions

- [ ] Workload-specific resource budgets and adaptive concurrency.
- [ ] Fetch/extraction cache and safe idempotent request cache.
- [ ] Optional local search/vector index.
- [ ] Ladybird/Obscura backends where capabilities justify them.
- [ ] Image/audio/video provider capabilities and artifacts.
- [ ] Multi-user identity/session isolation.
- [ ] Reproducible multi-platform releases and containers.

Priority rule: do not add provider logos before runtime, recovery, evidence, security, and testing contracts are solid.
