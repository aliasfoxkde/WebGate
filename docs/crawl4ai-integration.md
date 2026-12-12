# Crawl4AI integration

## Recommendation

Crawl4AI is a strong fit as an **optional self-hosted scraping and extraction worker**. It adds capabilities orthogonal to web-chat automation:

- Clean Markdown and fit-Markdown generation.
- CSS, XPath, regex, and schema-driven structured extraction.
- Explicitly configured LLM-assisted extraction.
- Deep crawling (BFS, DFS, best-first) and adaptive crawling.
- URL discovery from sitemaps/Common Crawl, batch runs, and memory-aware dispatch.
- JavaScript rendering, scrolling/lazy-load handling, link/media/metadata extraction.
- Persistent browser profiles, cookies, sessions, hooks, proxy configuration, caching, resumable crawl state.
- Screenshots, PDFs, a self-hosted REST API, CLI, Docker server, and MCP capability.

The upstream README reviewed on 2026-12-10 describes v0.9.6 (20 November 2026), Python 3.10+, and Apache-2.0 with a separate attribution condition. Re-check the release and license before pinning a runtime.

## Keep it outside the Rust core

Crawl4AI is Python and uses a substantial stack including Playwright/Patchright, lxml, aiohttp/httpx, NumPy, Pillow, and other packages. Do not pull these dependencies into Cargo or embed Python in the WebGate control plane.

Preferred integration:

```text
WebGate Rust service
       |
  Crawl4AI adapter
       | HTTP + bearer token
       v
Crawl4AI self-hosted Docker service
       |
 Python / Playwright / browser pool
       |
 public web pages
```

This preserves a Rust-first user-facing binary while isolating browser/crawler dependencies in a replaceable worker.

## Local operation by default

Use the self-hosted Docker server or Python library. Do not make Crawl4AI Cloud a default dependency: hosted search/SERP/answer endpoints and managed proxies/browser infrastructure are separate services and are not implied by the self-hosted server feature set.

The self-hosted server documents token-protected REST operations including Markdown/HTML retrieval, crawl and crawl streaming, screenshots, PDFs, and JavaScript execution, plus a dashboard/playground and MCP support. Keep the token in a secret manager or environment variable.

Example local deployment (pin a reviewed version/digest before production):

```bash
export CRAWL4AI_API_TOKEN="$(openssl rand -hex 32)"
docker run -d --name webgate-crawl4ai \
  --restart unless-stopped --shm-size=1g \
  -p 127.0.0.1:11235:11235 \
  -e CRAWL4AI_API_TOKEN="$CRAWL4AI_API_TOKEN" \
  unclecode/crawl4ai:<PINNED_VERSION>
```

Configure WebGate with `WEBGATE_CRAWL4AI_URL` and `WEBGATE_CRAWL4AI_TOKEN`. Bound concurrency, URL count, crawl depth, time, response sizes, and artifacts.

## WebGate crawler contract

- `scrape(url, options) -> ScrapeResult`
- `crawl(seed, crawl_policy) -> JobId`
- `extract(document, schema, options) -> StructuredResult`
- `screenshot(url, options) -> ArtifactRef`
- `render_pdf(url, options) -> ArtifactRef`

Normalize results into the WebGate evidence model: requested/final URL, title, fetched timestamp, HTTP status when available, MIME type, raw/fit Markdown references, links, structured fields, content hash, warnings, and artifact IDs.

LLM extraction is opt-in. Prefer deterministic CSS/XPath/regex extraction where possible. When semantic extraction is needed, route it through an operator-configured local inference backend rather than introducing a hidden external API key.

## MCP strategy

Crawl4AI has its own MCP functionality. WebGate should expose a first-party MCP facade over its runtime contracts so clients see one consistent tool catalogue and security boundary. The Crawl4AI adapter calls its REST API by default. Optional direct MCP pass-through can be added for deployments that want Crawl4AI-native tools, but do not expose duplicate tools by default.

## Limitations

- Crawl4AI is a crawler/extractor, not a ChatGPT/Claude provider adapter.
- It uses its own browser lifecycle and Playwright stack; it does not automatically inherit agent-browser's browser engine selection or Lightpanda's footprint.
- Its self-hosted features differ from Crawl4AI Cloud; do not assume hosted search/SERP/answer APIs exist locally.
- Proxy/stealth capabilities must not be used to bypass access controls, authentication barriers, quotas, or source terms.
- The upstream LICENSE includes a specific attribution condition. The requested attribution is present in `NOTICE` and `THIRD_PARTY.md`.

## Sources

- https://github.com/unclecode/crawl4ai
- https://github.com/unclecode/crawl4ai/blob/main/LICENSE
- https://docs.crawl4ai.com/
