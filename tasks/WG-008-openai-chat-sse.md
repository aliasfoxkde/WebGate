# WG-008 - OpenAI chat and SSE streaming

Priority: P1 · Status: done · Depends on WG-003 and WG-004.

Implement OpenAI-compatible chat completion endpoint with support for both streaming (SSE) and non-streaming responses. The endpoint must accept ChatCompletionRequest and return responses in OpenAI format.

Acceptance:
- POST /v1/chat/completions accepts OpenAI-format requests.
- Non-streaming responses return ChatCompletionResponse.
- Streaming responses use Server-Sent Events (SSE) format.
- Provider registry integration for model selection.
- Error responses follow OpenAI error format.
- Tests cover both streaming and non-streaming modes.

## Implementation

`POST /v1/chat/completions` in `webgate-api` serves non-streaming `ChatCompletionResponse` and SSE streaming from the provider registry; OpenAI-shaped errors, bearer auth, and audit on every call. Tests cover both modes plus provider-not-configured behavior.