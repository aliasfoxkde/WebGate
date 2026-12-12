# Upstream source review

Review date: 2026-12-10. This is an architectural review, not a code-copy or security audit. Re-check release details and licenses at pinned revisions.

## Vercel agent-browser

https://github.com/vercel-labs/agent-browser

Useful ideas: native Rust CLI; background daemon; named sessions; CDP; Chrome for Testing default; documented Lightpanda/Obscura engines and CDP attachment; accessibility snapshots and element refs; navigation, interaction, downloads/uploads, session/auth, tracing, debugging, and MCP commands.

Decision: first browser-control integration. Supervise its documented CLI/process boundary; do not fork it or depend on private daemon endpoints. Pin a known version and parse documented structured output.

## Lightpanda

https://github.com/lightpanda-io/browser

Useful ideas: Zig headless browser for agents; CLI fetch/run/agent modes; CDP and WebDriver BiDi; deterministic PandaScript; local model support.

Upstream README benchmarks 100 pages at 123 MB peak/5 seconds versus 2 GB/46 seconds for its stated AWS test. Treat this as an upstream workload-specific benchmark, not a WebGate guarantee.

Decision: lightweight first choice for compatible public retrieval. Not a Chromium-equivalent runtime. Keep persistent Chromium for complex authenticated web applications. External runtime remains separately licensed AGPL-3.0.

## WTAgent

https://github.com/XiXian42/wtagent

Useful ideas: provider-specific web adapters; common browser lifecycle; provider registry; outbound correlation markers; session restoration and structural diagnostics; conservative recovery when submission is uncertain; canonical transcripts; artifact hashing/validation; distinct image drivers.

Decision: reimplement architecture in Rust, not code. Make send confirmation, message identity, completion, usage-limit detection, and unknown completion explicit adapter responsibilities.

## Web-LLM-API-Bridge

https://github.com/AI-RedCode/Web-LLM-API-Bridge

Useful ideas: FastAPI gateway with OpenAI-compatible /v1/chat/completions; persistent Playwright contexts; configurable web-chat selectors; SSE/non-streaming shapes; VNC login and provider management.

Limitations: README calls it experimental; selector-only adapters are insufficient for mature providers with virtualized history, message identity, tool panels, native media, and composer-specific semantics. No LICENSE file found at reviewed repository path; do not copy code without license confirmation.

## Crawl4AI

https://github.com/unclecode/crawl4ai

Useful ideas: clean/fit Markdown; CSS/XPath/regex/schema and optional LLM extraction; BFS/DFS/best-first and adaptive crawl; URL seeding; browser rendering/scrolling; media and links; profiles/sessions/hooks/proxies; caching/resume; screenshots/PDFs; self-hosted REST API, CLI, Docker, and MCP.

Limitations: Python 3.10+ with Playwright/Patchright and a nontrivial dependency stack. Self-hosted features differ from Crawl4AI Cloud (do not assume cloud search/SERP/answer are available locally). Apache-2.0 plus extra attribution notice in published LICENSE.

Decision: optional self-hosted HTTP sidecar behind a WebGate-owned crawler contract. Do not embed Python in Cargo or make Crawl4AI Cloud required. Attribution is in NOTICE and THIRD_PARTY.md.

## Consolidated design

| Concern | Primary | Fallback/extension |
|---|---|---|
| Rust control plane/API/CLI | WebGate | — |
| Browser automation | agent-browser | direct Lightpanda/WebDriver adapter |
| Lightweight public retrieval | Lightpanda | Crawl4AI / Chromium |
| Authenticated web-chat UI | Chromium via agent-browser | other engine only after capability checks |
| Provider semantics | Bespoke Rust adapters | generic selector adapter for simple pages |
| Deep scrape/crawl/extract | Crawl4AI sidecar | future native Rust simple fetch |
| Source APIs | Rust connectors | browser/crawler retrieval as needed |
| MCP | WebGate-owned Rust facade | optional Crawl4AI MCP passthrough |

See [THIRD_PARTY.md](../THIRD_PARTY.md) for license handling.
