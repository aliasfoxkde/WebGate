# Architecture

## Decision summary

WebGate is a Rust modular monolith with isolated, replaceable external runtimes. Keep the control plane in one deployable binary initially; split workers into services only when isolation, scaling, or fault-containment requirements justify it.

The system has four execution classes:

1. **Chat providers** — browser-backed model interfaces, including web-chat applications.
2. **Research connectors** — source-specific search and retrieval interfaces.
3. **Browser/crawler runtimes** — page navigation, rendering, scraping, crawling, and extraction.
4. **Local inference backends** — optional local OpenAI-compatible servers selected by Amortyx or WebGate policy.

These classes share a job/runtime envelope but keep different capability contracts. A research connector is not a chat model; a browser engine is not a provider; a provider's web UI is not an official model API.

## System topology

```text
                   Amortyx / clients / MCP hosts
                               |
          +--------------------+--------------------+
          |                    |                    |
    OpenAI-compatible       WebGate CLI          MCP server
       HTTP/SSE             local process       stdio / HTTP
          |                    |                    |
          +--------------------+--------------------+
                               |
                       WebGate Rust core
         +---------------------+---------------------+
         |                     |                     |
      API facade          Runtime engine          Registries
         |             +------+-------+         +----+------+
         |             |              |         |           |
    OpenAI types    Scheduler       Job store  Providers  Connectors
                        |              |         |           |
                   Session pool    Artifacts  Browser      Source
                        |              |      adapters     adapters
                        +--------------+---------+-----------+
                                       |                     |
                                  agent-browser         HTTP/API sources
                                       |                 Reddit, X,
                                  Chromium /             GitHub, RSS
                                  Lightpanda
                                       |
                                Crawl4AI sidecar
```

## Crate boundaries

- `webgate-core`: provider-neutral API/domain types, capability declarations, errors, IDs, and normalized evidence.
- `webgate-browser`: browser command/process contracts, engine capabilities, session identity, and lifecycle.
- `webgate-providers`: provider descriptors, model discovery, chat/media adapter contracts, and provider workflows.
- `webgate-connectors`: source connector contracts, evidence normalization, and connector registry.
- `webgate-runtime`: request routing, scheduler, quotas, session affinity, durable jobs, deduplication, and artifact lifecycle.
- `webgate-api`: Axum routes and compatibility mappings.
- `webgate-cli`: service lifecycle, provider/connector management, diagnostics, MCP entry point, and direct operations.

Dependencies point inward toward `webgate-core`; provider and connector implementations must not depend on the HTTP layer.

## Control plane versus data plane

The Rust process is the control plane: authenticates and validates requests, selects capabilities, manages concurrency, supervises sidecars, normalizes output, persists job state, and exposes API/MCP/CLI interfaces.

Browser engines and Crawl4AI are data-plane workers. They run in independent processes or containers with explicit resource limits and narrow interfaces. A crashed browser worker must not crash the API server.

## Browser strategy

Use agent-browser as the first browser automation integration because it provides a native Rust CLI and daemon-backed sessions, with Chrome for Testing as its default engine and documented Lightpanda/Obscura engine options. WebGate communicates through its documented CLI/process boundary instead of embedding a copy of its implementation.

Use Lightpanda directly for high-volume public-site retrieval and compatible automation, including its fetch, run, and CDP interfaces. Use Chromium for authenticated provider sessions where persistent profiles, uploads/downloads, and complex UI behavior are required. Engine capabilities are explicit and checked before an operation.

Ladybird and Obscura remain optional backends, not mandatory runtime dependencies. Their protocol compatibility does not prove application compatibility.

## Crawl and extraction strategy

Crawl4AI is an optional self-hosted crawler/extraction sidecar, not the core browser controller. It supplies multi-page crawling, clean/fit Markdown, structured extraction, screenshots/PDFs, sessions, caching, and an optional MCP surface. WebGate owns canonical scrape/crawl request and evidence formats, and can route to Crawl4AI or another crawler later.

A future native Rust retrieval path may use HTTP fetching and HTML parsing for simple pages. It should not duplicate Crawl4AI's complex browser/crawl capabilities in the first milestone.

## API, MCP, and CLI share one runtime

All interfaces call the same typed runtime operations. Do not implement separate business logic in HTTP handlers, MCP handlers, and CLI commands.

- HTTP offers OpenAI-compatible chat, models, images, research, and job resources.
- MCP exposes bounded tools for search, fetch, scrape, crawl, extract, research, providers, and job management.
- CLI offers service management, diagnostics, connector/provider listing, and direct one-shot operations.

## Failure and recovery semantics

- Bound every process, network, browser, and provider operation with timeouts and output limits.
- Use correlation IDs across API requests, jobs, provider turns, browser actions, and artifacts.
- Preserve the difference between `failed_before_submit`, `submitted_waiting`, `completed`, `failed`, and `completion_unknown`.
- Never auto-replay a non-idempotent remote turn when it is unclear whether the provider accepted it.
- Retry idempotent retrieval operations only under bounded policy and source-aware backoff.
- Store citations and artifact provenance independent of the model response.

## Non-goals

- Reimplementing a full browser engine in Rust.
- Copying/forking agent-browser, WTAgent, Crawl4AI, or Lightpanda.
- Using browser automation to evade access controls, paid quotas, CAPTCHAs, paywalls, or provider terms.
- Making cloud scraping or hosted LLM APIs required dependencies.
- Making WebGate itself an LLM; local inference is an external backend.
