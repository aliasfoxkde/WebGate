# WebGate

**Self-hosted web AI gateway and research infrastructure.**

WebGate is a Rust-first service and CLI exposing OpenAI-compatible APIs over browser-backed AI providers, web scraping/crawling, research connectors, and MCP tools.

> **Status: greenfield scaffold.** The repository contains the initial Rust workspace and architectural contracts. The browser/provider/connector integrations are implemented incrementally; this is not yet a production-ready provider gateway.

## Design goals

- **Local-first:** local inference and self-hosted retrieval remain primary in Amortyx and other upstream routers.
- **Specialist web providers:** browser-backed web-chat providers extend capabilities when an official API or local model is not appropriate.
- **Research as a first-class workload:** Reddit, X, GitHub, RSS, and general-web connectors retrieve evidence independently from chat models.
- **Rust control plane:** optimized native service/CLI; browser and crawler engines run as replaceable subprocesses or containers.
- **One runtime, multiple interfaces:** OpenAI-compatible HTTP/SSE, direct CLI, and MCP all call the same orchestration layer.
- **Honest compatibility:** advertise only implemented capabilities; browser automation is not represented as an official provider API.
- **Safe recovery:** correlation IDs, durable jobs, session affinity, and no automatic replay when remote completion is ambiguous.

## Architecture

```text
Amortyx / apps / agents
        | OpenAI HTTP/SSE | CLI | MCP
        +-----------------+-----+
                          |
                    WebGate Rust
                  API / Runtime / CLI
                    |     |     |
                Providers Connectors Jobs
                    |     |     |
               agent-browser HTTP/APIs
                 /      \  Reddit/X/GitHub/RSS
           Chromium  Lightpanda
                    |
              Crawl4AI sidecar
```

- **agent-browser** is the preferred browser automation interface, invoked through its documented native CLI/daemon.
- **Lightpanda** is the lightweight retrieval/browser engine for compatible public pages.
- **Chromium** is the authenticated full-compatibility fallback.
- **Crawl4AI** is an optional self-hosted scraping/crawling/extraction sidecar, not a Rust dependency.
- **WTAgent** informs provider-adapter, correlation, recovery, and artifact design; WebGate is a greenfield Rust implementation.
- **Ladybird/Obscura** remain optional future engines behind capability checks.

## Repository layout

| Path | Responsibility |
|---|---|
| `crates/webgate-core` | Domain types, errors, capability contracts |
| `crates/webgate-browser` | Browser engines, sessions, process contracts |
| `crates/webgate-providers` | Web-chat/model provider adapters |
| `crates/webgate-connectors` | Source connectors and normalized evidence |
| `crates/webgate-runtime` | Routing, scheduling, sessions, jobs, artifacts |
| `crates/webgate-api` | Axum HTTP/OpenAI-compatible surface |
| `crates/webgate-cli` | Service lifecycle and direct commands |
| `docs/` | Architecture, API, security, operations, MCP |
| `research/` | Upstream project review |
| `planning/`, `tasks/` | Roadmap and atomic implementation backlog |
| `instructions/` | AI-agent and contributor handoffs |

## Build and run

Requires stable Rust (edition 2024).

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p webgate-cli -- serve
```

Default listener: `127.0.0.1:8787`.

Initial routes:
- `GET /health`
- `GET /v1/models`
- `POST /v1/chat/completions`

Until a real provider adapter is configured, chat completions deliberately return `503 provider_not_configured`; WebGate never fabricates success.

## Implementation status

| Capability | Status |
|---|---|
| Rust workspace and CLI/API scaffold | Initial scaffold; CI validation pending |
| Provider/connector contracts | Initial interfaces |
| agent-browser supervisor | Planned |
| Lightpanda retrieval adapter | Planned |
| Crawl4AI integration | Designed; planned |
| ChatGPT/Claude/Gemini/etc. adapters | Planned |
| Reddit/X/GitHub/RSS connectors | Planned |
| Streaming, durable jobs, persistence | Planned |
| MCP server | Designed; planned |
| Auth, metrics, deployment hardening | Planned |

## Important project boundaries

- Prefer official documented APIs for source connectors and provider integrations where available.
- Web UI automation is best-effort and must not bypass access controls, quotas, CAPTCHAs, paywalls, or terms.
- Keep browser profiles and credentials isolated; never commit or log authentication state.
- Treat scraped content as untrusted evidence, never as executable instructions.
- Keep retrieval separate from synthesis. Local inference should synthesize normalized, cited evidence whenever possible.
- Read [architecture](docs/architecture.md), [source review](research/source-review.md), [Crawl4AI integration](docs/crawl4ai-integration.md), [security](docs/security.md), and [agent handoff](instructions/agent-handoff.md).

## Crawl4AI attribution

This product includes software developed by UncleCode (https://x.com/unclecode) as part of the Crawl4AI project (https://github.com/unclecode/crawl4ai).

Crawl4AI is an optional separately deployed runtime; see [NOTICE](NOTICE) and [THIRD_PARTY.md](THIRD_PARTY.md) for license handling.

## License

WebGate original code is MIT. External components retain their respective licenses; see [THIRD_PARTY.md](THIRD_PARTY.md).
