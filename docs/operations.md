# Operations and deployment

## Deployment units

1. WebGate Rust binary/service.
2. agent-browser plus a supported browser engine for interactive browser tasks.
3. Optional Crawl4AI Docker sidecar for deeper crawling and extraction.
4. Optional local model server(s), normally managed by Amortyx/operator.
5. Persistent data directory for jobs, browser profiles, and artifacts.

Start with one host and a modular monolith. Keep workers external and restartable.

## Listener and ports

- WebGate: TCP 8787, loopback by default.
- agent-browser: managed daemon/session lifecycle; do not expose daemon control externally.
- Lightpanda CDP/WebDriver: loopback or Unix socket only.
- Crawl4AI: local TCP 11235, bound to 127.0.0.1.
- Local model endpoints: deployment-configured; not assumed.

## Persistence

Separate job/idempotency database, browser profiles/storage state, evidence cache, artifacts, and logs/traces. Apply retention/cleanup policies. Encrypt browser-profile backups.

## Health and diagnostics

Expose liveness and readiness separately. Optional integrations should not make the core service unavailable. CLI `doctor` reports binary discovery/version, permissions, config validity, sidecar connectivity, and provider session status where safe.

## Capacity

Budget API requests, browser sessions, provider concurrency, crawl workers, connector rate limits, and artifact storage independently. A large crawl must not starve chat. Use separate bounded queues/backpressure by workload class.
