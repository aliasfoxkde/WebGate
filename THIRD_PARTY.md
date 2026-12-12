# Third-party components and attribution

WebGate keeps upstream projects as replaceable external runtimes or protocol integrations. No upstream implementation is copied into this repository unless a later change explicitly records the source, license, notices, and review.

| Project | Role | License / handling |
|---|---|---|
| [agent-browser](https://github.com/vercel-labs/agent-browser) | Preferred browser automation CLI/daemon | Apache-2.0. Use as an external tool; preserve notices when redistributing it. |
| [Lightpanda](https://github.com/lightpanda-io/browser) | Lightweight headless browser for public retrieval and compatible automation | AGPL-3.0. Keep as a separately installed/containerized process; review obligations before modifying or redistributing it. |
| [Crawl4AI](https://github.com/unclecode/crawl4ai) | Optional scraping/crawling/extraction sidecar | Apache-2.0 with an additional attribution condition in its published LICENSE. See NOTICE. |
| [WTAgent](https://github.com/XiXian42/wtagent) | Reference for provider adapters, recovery, correlation, and artifacts | MIT. WebGate is a greenfield implementation, not a code port. |
| [Web-LLM-API-Bridge](https://github.com/AI-RedCode/Web-LLM-API-Bridge) | Reference for OpenAI-compatible API normalization and configurable browser providers | No LICENSE file was found at the reviewed repository path. Treat code as all-rights-reserved unless an explicit license is confirmed. |

## Required Crawl4AI attribution

> This product includes software developed by UncleCode (https://x.com/unclecode) as part of the Crawl4AI project (https://github.com/unclecode/crawl4ai).

Crawl4AI's published license includes this additional attribution condition for public uses and distributions. The statement is included in NOTICE and the project README. Re-check upstream license/notice requirements for the exact version deployed.

## Dependency policy

- Pin external runtime versions and image digests; do not track `latest` in production.
- Record upstream version, checksum/image digest, license, and update date when adding a managed runtime.
- Avoid vendoring browser projects or Python runtimes into the Rust workspace.
- Re-check licenses and notices before redistributing binaries, containers, or modified upstream tools.
- Review upstream release notes and security advisories before upgrades.
