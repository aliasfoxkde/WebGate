# WebGate roadmap

Statuses: planned, in_progress, blocked, done. Update only when implementation and tests support the status.

## Phase 0 — Repository foundation

- [x] Greenfield architecture and crate boundaries.
- [x] Upstream review and licensing boundaries.
- [x] Local-first, recovery, evidence, security, crawler, and MCP decisions.
- [x] Rust workspace/API/CLI scaffold.
- [x] CI workflow.
- [x] First CI run green; fix compile/lint issues.

Exit: reproducible quality gates; one binary starts; health/model routes work; chat returns provider-not-configured rather than fabricated completions.

## Phase 1 — Runtime contracts

- [x] Typed provider, connector, browser, job, evidence, artifact, and capability models.
- [x] Provider/connector registries and discovery.
- [x] Bounded scheduler, per-backend concurrency, cancellation, timeouts, circuit states.
- [x] Durable job/session persistence.
- [x] Idempotency and conservative remote submission recovery.
- [x] Config validation and doctor.

Exit: fake adapters exercise routing, jobs, cancellation, recovery without external accounts.

## Phase 2 — Browser and web-chat providers

- [x] agent-browser discovery, version check, supervised sessions, typed command interface.
- [x] Browser engine capability declarations and session ownership.
- [x] Lightpanda fetch adapter (raw HTML; capability-gated, fake-runner tested; not yet wired into the runtime).
- [x] Persistent browser profiles via the agent-browser supervisor (session_root).
- [x] Generic selector-based adapter for simple web chats.
- [x] Provider-specific send correlation/completion detection.
- [x] Provider presets (ChatGPT, Gemini, Claude, Perplexity, DeepSeek, Grok, Kimi, GLM) as operator-tunable generic-adapter configs; provider-specific adapters remain future work.
- [x] Image provider and artifact validation contracts.

Exit: one provider handles streaming/non-streaming requests with session isolation, quota detection, and safe recovery.

## Phase 3 — Scraping and research

- [x] Canonical evidence model, citation IDs, source timestamps, deduplication.
- [x] Lightpanda one-shot public page fetch.
- [x] Crawl4AI HTTP sidecar for bounded scrape/crawl/extract.
- [x] GitHub API connector.
- [x] RSS/Atom connector.
- [x] Reddit connector via authorized API.
- [x] X connector via operator-authorized API.
- [x] Multi-source research jobs and evidence export.
- [x] Screenshot/PDF/image/download artifact storage with retention.

Exit: research job retrieves from two connector classes and returns cited normalized records independently of synthesis.

## Phase 4 — MCP and production hardening

- [x] OpenAI chat compatibility and SSE tests.
- [x] Model/provider/connector discovery.
- [x] Async research/image/crawl endpoints.
- [x] Native MCP stdio tools on shared runtime.
- [x] MCP Streamable HTTP with authentication.
- [x] Auth, audit, and SSRF controls (bearer auth, egress policy, redacted audit log).
- [x] Scopes, upload/download and retention controls.
- [x] Metrics, readiness, tracing, redacted logs.
- [x] systemd and Docker deployment examples.

Exit: independently managed service behind Amortyx or direct local clients.

## Phase 5 — Optimization and extensions

- [x] Workload-specific resource budgets and adaptive concurrency.
- [x] Fetch/extraction cache and safe idempotent request cache.
- [x] Optional local search/vector index.
- [x] Ladybird/Obscura backends where capabilities justify them.
- [ ] Image/audio/video provider capabilities and artifacts (contracts exist; no provider implements image generation yet).
- [ ] Multi-user identity/session isolation.
- [x] Reproducible multi-platform releases and containers.

Priority rule: do not add provider logos before runtime, recovery, evidence, security, and testing contracts are solid.
