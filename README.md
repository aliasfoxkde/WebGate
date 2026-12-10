# WebGate

**Self-hosted web AI gateway and research infrastructure.**

WebGate is a Rust-first service and CLI that exposes an OpenAI-compatible API over a modular execution fabric: browser-backed web AI providers, lightweight browser automation, and source connectors for research and retrieval.

> **Project status: architecture and scaffold phase.** The repository is being initialized. The HTTP service scaffold is not yet a production-ready provider gateway; browser/provider/connector adapters are implemented incrementally according to [the roadmap](planning/ROADMAP.md).

## Design goals

- Local-first: local inference and self-hosted retrieval remain the preferred execution path in the upstream router.
- Browser-backed specialists: provide one controlled interface to web-chat capabilities when a provider's web UI is the appropriate backend.
- Research as a first-class workload: query sources such as Reddit, X, GitHub, RSS and the general web independently of chat providers.
- Rust control plane: one optimized native service/CLI, with browser engines and provider applications isolated as subprocesses or remote services.
- Honest compatibility: expose only capabilities actually implemented by a backend; never imply that browser automation is equivalent to an official provider API.
- Recoverable execution: durable jobs, request correlation, session affinity, conservative retry semantics, and artifact provenance.
- Maintainable delivery: small crates, explicit contracts, ADRs, atomic tasks, CI, and reproducible releases.

## Architecture at a glance

```text
Amortyx / applications / agents
              |
       OpenAI-compatible API
              |
       WebGate Rust service
       |        |          |
    Runtime  Providers  Connectors
       |        |          |
    Scheduler  Adapter    Source API
       |        |          |
       +--- Browser / Retrieval backends ---+
              |                  |
         agent-browser       HTTP / APIs
          + Lightpanda       Reddit / X
          + Chromium         GitHub / RSS
          + future engines   Search / Web
```

The initial browser automation integration is **agent-browser**, invoked as a managed native CLI/daemon. It already provides a Rust CLI and supports Chrome for Testing, Lightpanda, Obscura, CDP attachment, and cloud browser providers. Lightpanda is also treated as a standalone retrieval/browser runtime. Authenticated web-chat sessions default to persistent Chromium until a lighter engine proves the required session and DOM capabilities.

## Repository layout

| Path | Responsibility |
|---|---|
| `crates/webgate-core` | Shared API types, errors, IDs, and execution contracts |
| `crates/webgate-browser` | Browser process/client abstractions and engine capabilities |
| `crates/webgate-providers` | Web-chat provider adapters and model discovery |
| `crates/webgate-connectors` | Research source connectors and normalized evidence |
| `crates/webgate-runtime` | Routing, scheduling, sessions, jobs, and orchestration |
| `crates/webgate-api` | Axum HTTP API and OpenAI-compatible surface |
| `crates/webgate-cli` | Service lifecycle, diagnostics, and CLI workflows |
| `docs/` | Architecture, API, operations, security, and development guides |
| `research/` | Upstream project review and extracted design decisions |
| `planning/`, `tasks/` | Roadmap and atomic implementation backlog |
| `instructions/` | Agent and contributor handoffs |

## Quick start

Prerequisites: stable Rust toolchain and Cargo. Browser integrations are optional until their corresponding adapter is enabled.

```bash
git clone https://github.com/aliasfoxkde/WebGate.git
cd WebGate
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p webgate-cli -- serve
```

The scaffold listens on `127.0.0.1:8787` by default:

- `GET /health`
- `GET /v1/models`
- `POST /v1/chat/completions`

Chat completions return a clear `503` until a compatible provider adapter is registered. This is deliberate: no fake provider responses or silent fallbacks.

## Configuration

Copy `.env.example` and `config/webgate.example.toml` as starting points. Secrets belong in environment variables or a dedicated secret store, never in tracked configuration.

## Compatibility and execution model

- **agent-browser** is the preferred automation control interface. WebGate owns its process lifecycle, sessions, timeouts, and output parsing; it does not fork its code.
- **Lightpanda** is the preferred lightweight engine for public-site retrieval and compatible automation. It is not assumed to support every authenticated web application or every Chromium feature.
- **Chromium** is the full-featured fallback for authenticated applications, persistent profiles, uploads/downloads, and complex UI behavior.
- **Ladybird** and **Obscura** remain optional future backends behind capability-gated interfaces.
- **WTAgent** is an architectural reference for provider-specific adapters, message correlation, recovery, and artifact handling; WebGate is a new Rust implementation, not a code port.
- **Web-LLM-API-Bridge** is a reference for OpenAI-compatible API normalization and configurable web-chat providers.

See [research/source-review.md](research/source-review.md), [architecture](docs/architecture.md), and [browser runtime design](docs/browser-runtime.md).

## Current implementation status

| Component | Status |
|---|---|
| Rust workspace and crate boundaries | Scaffold |
| Health and model discovery endpoints | Scaffold |
| OpenAI chat request/response types | Scaffold |
| Provider and connector contracts | Scaffold |
| agent-browser process integration | Planned |
| Lightpanda fetch integration | Planned |
| Authenticated provider adapters | Planned |
| Reddit / X / GitHub / RSS connectors | Planned |
| Streaming, durable jobs, persistence | Planned |
| Metrics, auth, deployment hardening | Planned |

## Project principles

1. Prefer official, documented APIs for data sources and provider integrations where available.
2. Treat web UI automation as a best-effort adapter, not a guaranteed API or a means of bypassing access controls, quotas, CAPTCHAs, or provider terms.
3. Do not automatically replay a request when remote submission/completion is ambiguous.
4. Keep browser profiles and authentication material isolated per provider and never log secrets, cookies, or message bodies by default.
5. Normalize citations, URLs, timestamps, source metadata, and artifacts so local models can analyze evidence without depending on the retrieval engine.
6. Keep browser runtime choices replaceable; no provider adapter should hard-code Chromium-specific control code.
7. Local AI remains primary. WebGate is a capability expansion and research gateway, not a replacement for the local inference stack.

## Contributing

Read [development](docs/development.md), [security](docs/security.md), and the [agent handoff](instructions/agent-handoff.md) before implementation work. Every feature should have an atomic task, tests, documentation, and an explicit capability/compatibility statement.

## License

WebGate original code is licensed under MIT. See [LICENSE](LICENSE). External browser binaries and upstream tools retain their own licenses; see [THIRD_PARTY.md](THIRD_PARTY.md).
