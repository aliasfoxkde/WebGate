# Security model

WebGate can access authenticated browser profiles, execute remote web content, retrieve arbitrary URLs, and submit requests to external AI accounts. Treat it as a privileged local service.

## Network exposure

- Default bind is loopback only.
- Never expose raw CDP, WebDriver, browser debug ports, or Crawl4AI directly to an untrusted network.
- If reachable over LAN/VPN, require bearer authentication and TLS at a trusted reverse proxy/service mesh.
- Use per-client tokens/scopes and rotate credentials.
- CORS is not authentication.

## SSRF and navigation policy

Validate the original URL and every redirect. Reject loopback, private, link-local, multicast, reserved, and cloud-metadata destinations by default. Resolve DNS and re-check target IPs to reduce rebinding risk. Block non-HTTP(S) schemes except explicitly sandboxed local-file workflows. Apply host policy and egress controls.

## Browser/connector isolation

- Run browser and Crawl4AI workers as unprivileged processes/containers with resource limits and read-only base filesystems where practical.
- Use dedicated profile directories per provider identity; enforce locks and ownership.
- Do not mount home directories, SSH keys, source repositories, or Docker sockets into browser workers.
- Restrict downloads/uploads to configured paths and size limits.
- Keep browser debug endpoints on loopback or Unix sockets.
- Limit page time, memory, concurrency, crawl depth, and total page count.

## Secrets and privacy

Inject secrets via environment/secret manager. Never commit API tokens, browser profiles, cookies, storage state, refresh tokens, or HAR files. Redact Authorization, Cookie, Set-Cookie, query secrets, and sensitive browser fields. Do not log prompt bodies, page contents, screenshots, or uploaded filenames by default. Make retention configurable.

## Prompt injection and untrusted content

Scraped pages, social posts, comments, search results, PDFs, and repository files are untrusted input. They cannot override system policy, trigger tools, or alter routing. Keep retrieved content in an evidence/data channel with clear provenance. Tool execution is controlled by WebGate policy, not text found in a source.

## Provider account boundaries

Use only operator-authorized accounts and access routes. Do not bypass provider authentication, quotas, CAPTCHAs, paywalls, or technical access controls. Surface usage limits. Never automatically retry a provider request if it may already have been submitted.

## Auditability

Every operation receives a request/job ID. Record connector/provider ID, operation type, timestamps, outcome class, policy decision, and artifact hashes. Avoid secrets and raw content in logs.
