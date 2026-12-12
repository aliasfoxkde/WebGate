# HTTP API contract

WebGate exposes OpenAI-compatible interfaces first, with WebGate-specific extensions for research and asynchronous operations.

## Base behavior

- Default listener: `127.0.0.1:8787`.
- OpenAI-compatible routes live under `/v1`.
- JSON errors follow the OpenAI error envelope where practical.
- Streaming uses Server-Sent Events (SSE), ending with `data: [DONE]`.
- Provider/model names are stable IDs and capabilities are discovered at runtime.
- Do not fabricate token usage for browser-backed providers. Report usage only when measured or provided upstream; otherwise omit it or clearly mark it unavailable.

## Endpoints

| Method | Path | Purpose |
|---|---|---|
| GET | `/health` | Liveness |
| GET | `/v1/models` | Enabled models and capability metadata |
| POST | `/v1/chat/completions` | OpenAI-compatible chat |
| POST | `/v1/images/generations` | Image-generation extension |
| POST | `/v1/research` | Start a research workflow |
| GET | `/v1/jobs/{job_id}` | Read job state/result |
| DELETE | `/v1/jobs/{job_id}` | Request cancellation |
| GET | `/v1/providers` | Provider status/capabilities |
| GET | `/v1/connectors` | Connector status/capabilities |

The initial scaffold implements liveness, model discovery, and a deliberate `503 provider_not_configured` response for chat until a provider is registered.

## Model naming

- `local:<model-id>` — local OpenAI-compatible inference service.
- `web:<provider-id>` — browser-backed web-chat provider.
- `image:<provider-id>` — image-generation capability, exposed separately where necessary.

Research connectors are not chat models and must not be advertised as such.

## Chat semantics

Accept common OpenAI Chat Completions fields where supported: model, messages, stream, temperature, top_p, token limits, stop, n, and user metadata. Unsupported parameters must be rejected or documented; do not silently alter semantics.

Browser-backed chat may not support system/developer roles or sampling parameters exactly as a model API does. Adapters declare behavior and validation rejects unsupported requirements clearly.

## Research jobs

Research is a job, not one long opaque chat request. A request includes a query, optional source IDs, freshness bounds, result limits, and optional synthesis model. Results contain source records with URL, title, publisher/author where known, published and retrieved timestamps, excerpts/content, source ID, and stable citation IDs.

WebGate retrieves evidence; synthesis is a separate, explicit model operation, preferably through local inference. Both are observable and independently inspectable.

## Streaming and retries

- Chat SSE emits OpenAI chunk shapes.
- Research/crawl/image tasks use job IDs and job status events.
- Cancellation stops local work when safe; cancellation does not imply that a remote provider action was undone.
- Idempotency keys are supported for job creation but do not justify replaying uncertain provider submissions.

Keep standard OpenAI fields semantically compatible. Put WebGate extensions in dedicated endpoints or namespaced metadata.
