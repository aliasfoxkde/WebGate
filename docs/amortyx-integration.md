# Amortyx Integration Guide

WebGate exposes an OpenAI-compatible HTTP API that Amortyx can use as a web AI gateway and research infrastructure backend.

## Endpoint Configuration

WebGate runs as a standalone service. Amortyx registers it as a generic
`openai_compatible` provider entry (see
`crates/amortyx-router/examples/production_config.yaml` in the Amortyx repo):

```yaml
# Amortyx router configuration example
providers:
  entries:
    - name: "webgate"
      provider_type: "openai_compatible"
      base_url: "http://127.0.0.1:8787/v1"
      api_key_env: "WEBGATE_API_TOKEN"  # omit if WebGate runs auth-free on loopback
      models:
        - name: "chatgpt"    # model IDs are WebGate provider IDs; see GET /v1/models
        - name: "gemini"
```

Amortyx appends the default `chat/completions` wire path to `base_url`, which
matches WebGate's `POST /v1/chat/completions`. The bearer token from
`api_key_env` is sent as `Authorization: Bearer <token>`, which WebGate
validates when `WEBGATE_API_TOKEN` is set.

## Available Endpoints

### Chat Completions (OpenAI-compatible)

```
POST /v1/chat/completions
Authorization: Bearer <token>  # Optional if WEBGATE_API_TOKEN is not set
Content-Type: application/json

{
  "model": "chatgpt",
  "messages": [{"role": "user", "content": "Hello"}],
  "stream": false
}
```

Supported models depend on configured web-chat providers. List available models:

```
GET /v1/models
```

### Research and Retrieval

WebGate exposes research connectors (GitHub, RSS, Reddit, X) and retrieval
through dedicated endpoints, not the OpenAI-compatible chat API:

```
POST /v1/research   # multi-source research job over enabled connectors
POST /v1/fetch      # one-shot page fetch (raw HTML)
POST /v1/crawl      # deep crawl via the Crawl4AI sidecar (if enabled)
```

### Jobs, Artifacts, and Images

```
GET  /v1/jobs            # list durable jobs
POST /v1/jobs            # submit a job
GET  /v1/jobs/{id}       # job status
GET  /v1/artifacts       # list stored artifacts
POST /v1/artifacts       # upload an artifact
GET  /v1/artifacts/{id}  # fetch an artifact
POST /v1/images/generations  # image generation (requires a provider that supports it)
```

### Health and Operations

```
GET /health     # liveness
GET /ready      # readiness
GET /metrics    # Prometheus metrics
GET /v1/audit   # audit trail
```

`GET /health` returns `{"status": "ok", "service": "webgate"}`.

## Configuration

WebGate reads a TOML config file (`config/webgate.toml`; see
`config/webgate.example.toml`) for server, browser, Crawl4AI, connector,
provider, and storage settings. Environment variables override the file, so
container deployments can configure WebGate without mounting a config file.

```bash
# Required
WEBGATE_HOST=127.0.0.1
WEBGATE_PORT=8787

# Optional: API authentication (required for non-loopback)
WEBGATE_API_TOKEN=your-secret-token

# Optional: Enable web-chat providers (comma-separated preset IDs, or "all")
WEBGATE_WEBCHAT_PROVIDERS=chatgpt,gemini,claude

# Optional: Enable data connectors
WEBGATE_GITHUB_TOKEN=ghp_xxx
WEBGATE_REDDIT_ENABLED=true
WEBGATE_X_BEARER_TOKEN=xxx
WEBGATE_RSS_ENABLED=true

# Optional: Crawl4AI sidecar (setting the URL enables it)
WEBGATE_CRAWL4AI_URL=http://localhost:11235
```

See `.env.example` for the complete list. Provider and connector enablement
can also be set in the config file (`[providers] enabled`, `[connectors]
enabled`); environment variables take precedence.

## Starting the Service

```bash
# Build
cargo build --release

# Run
./target/release/webgate serve

# Or with custom config
WEBGATE_PORT=9000 WEBGATE_API_TOKEN=secret ./target/release/webgate serve
```

## MCP Server

WebGate also exposes an MCP server for tool-based access:

```bash
# Stdio mode (for MCP hosts)
./target/release/webgate mcp

# HTTP mode
./target/release/webgate mcp-http --port 8788
```

## Verification

Test the endpoint:

```bash
# Health check
curl http://127.0.0.1:8787/health

# List models (requires configured providers)
curl http://127.0.0.1:8787/v1/models

# Chat completion (requires configured provider)
curl -X POST http://127.0.0.1:8787/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"model": "chatgpt", "messages": [{"role": "user", "content": "test"}]}'
```

## Troubleshooting

- **401 Unauthorized**: Set `WEBGATE_API_TOKEN` and include it in the `Authorization` header.
- **503 Service Unavailable**: No provider configured. Set `WEBGATE_WEBCHAT_PROVIDERS` or `[providers] enabled` in the config file.
- **Model not found**: Check `GET /v1/models` for available models.
- **Browser backend errors**: Ensure `agent-browser` is installed and in PATH (or set `WEBGATE_AGENT_BROWSER_BIN`).
- **Cloudflare challenge / "Wait timed out"**: The web-chat providers (chatgpt, claude, gemini) are served by headless Chromium through agent-browser. Cloudflare's bot detection blocks headless Chromium on these sites: the challenge page never resolves, and the input selector never appears. This is an environmental blocker, not a WebGate defect. The integration plumbing (router → WebGate → agent-browser) is verified; the provider page load is what fails. Options: (a) run agent-browser headed on a real display, (b) use a provider with an official API instead of the web UI, (c) wait for Cloudflare policy changes. Do not attempt to bypass the challenge — that would violate the provider's terms.

## Deployment state (2026-12-19)

WebGate is deployed as a systemd user service on this host:

- Binary: `~/.local/bin/webgate` (release build from `main`).
- Unit: `~/.config/systemd/user/webgate.service`, port 18800, loopback.
- Env: `~/.config/webgate/webgate.env` (token, enabled providers, log level).
- Amortyx router: `webgate` provider entry added to `/var/tmp/amortyx-router-dev.toml`
  (base_url `http://127.0.0.1:18800/v1`, `api_key_env: WEBGATE_API_TOKEN`),
  allow-list updated in `~/.config/amortyx/router-provider-policy.env`,
  token added to `~/.config/amortyx/router-credentials.env`.
- Verified: router registers the provider, `GET /v1/models` lists `chatgpt`
  through the router, and a chat request is forwarded to WebGate and processed.
  The chatgpt provider page load is blocked by Cloudflare (see Troubleshooting).