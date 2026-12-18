# MCP integration

WebGate exposes a first-party Model Context Protocol server over stdio for local agents and Streamable HTTP for trusted remote clients. Both transports call the same runtime and policy layer as the HTTP API.

## Tool groups

Implemented tools (only configured capabilities appear in `tools/list`):

| Tool | Purpose | Side effects |
|---|---|---|
| `webgate.sources.list` | Discover connectors | Read |
| `webgate.providers.list` | Discover providers/capabilities | Read |
| `webgate.web.search` | Search enabled sources | Read |
| `webgate.web.fetch` | Fetch a URL | Network read |
| `webgate.crawl` | Start a bounded crawl job | Job creation |
| `webgate.providers.chat` | Provider-backed chat | External submission |

Planned tools (not yet implemented):

| Tool | Purpose | Side effects |
|---|---|---|
| `webgate.web.scrape` | Render/extract a page | Network read/browser |
| `webgate.web.extract` | Extract fields from evidence | Read/compute |
| `webgate.research.start` | Start multi-source research | Job creation |
| `webgate.jobs.get` | Inspect job/evidence | Read |
| `webgate.jobs.cancel` | Request cancellation | State change |
| `webgate.images.generate` | Generate image | External submission |
| `webgate.artifacts.get` | Read artifact metadata/content | Read |

## Requirements

- Typed JSON schemas, strict arguments, stable names, and bounded output.
- Expose only configured capabilities.
- Separate read-only retrieval from external submissions and state-changing operations.
- Disclose tool side effects in descriptions.
- Require explicit policy approval for posting, messaging, deleting, or account changes. Initial connectors are read-only.
- Apply the same authentication, SSRF, rate, timeout, audit, and content-trust policies as HTTP.
- Isolate MCP client sessions by identity/token.
- Support cancellation/progress for long-running jobs where the chosen SDK allows it.
- Pin and test the Rust MCP SDK.

Crawl4AI also supports MCP, but WebGate's first-party facade is the default for consistency across browser, crawler, and data connectors. Optional direct Crawl4AI MCP pass-through is not the default.
