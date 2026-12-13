# Amortyx Integration Guide

WebGate exposes an OpenAI-compatible HTTP API that Amortyx can use as a web AI gateway and research infrastructure backend.

## Endpoint Configuration

WebGate runs as a standalone service. Configure Amortyx to point to the WebGate endpoint:

```yaml
# Amortyx configuration example
webgate:
  endpoint: http://127.0.0.1:8787
  api_key: ${WEBGATE_API_TOKEN}  # Optional, required for non-loopback
```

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

### Research Connectors

WebGate provides research connectors for GitHub, RSS, Reddit, and X. These are exposed through the MCP server and internal runtime, not directly via the OpenAI-compatible API.

### Health Check

```
GET /health
```

Returns `{"status": "ok", "service": "webgate"}`.

## Configuration

Set environment variables before starting WebGate:

```bash
# Required
WEBGATE_HOST=127.0.0.1
WEBGATE_PORT=8787

# Optional: API authentication (required for non-loopback)
WEBGATE_API_TOKEN=your-secret-token

# Optional: Enable web-chat providers
WEBGATE_WEBCHAT_PROVIDERS=chatgpt,gemini,claude

# Optional: Enable data connectors
WEBGATE_GITHUB_TOKEN=ghp_xxx
WEBGATE_REDDIT_ENABLED=true
WEBGATE_X_BEARER_TOKEN=xxx
WEBGATE_RSS_ENABLED=true

# Optional: Crawl4AI sidecar
WEBGATE_CRAWL4AI_URL=http://localhost:11235
```

See `.env.example` for the complete list.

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
- **503 Service Unavailable**: No provider configured. Set `WEBGATE_WEBCHAT_PROVIDERS`.
- **Model not found**: Check `GET /v1/models` for available models.
- **Browser backend errors**: Ensure `agent-browser` is installed and in PATH.