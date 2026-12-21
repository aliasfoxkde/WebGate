# Provider adapter design

## Purpose

A provider adapter translates a WebGate chat/media operation into one provider's actual interface and returns a normalized result. Provider adapters own application semantics; browser backends own browser control. Keep these responsibilities separate.

## Provider descriptor

Each adapter publishes a descriptor with:

- Stable provider ID and display label.
- Enabled/authenticated/ready state (do not expose secrets).
- Available model identifiers and selected model state when discoverable.
- Capabilities: chat, streaming, attachments, image generation, reference images, conversation resume, native tool use, usage reporting.
- Constraints: session concurrency, supported roles/parameters, input size hints, cooldown/quotas, and whether conversation affinity is required.

Advertise only the features confirmed by the adapter. A web interface may not support all API parameters, roles, structured outputs, or streaming guarantees.

## Adapter lifecycle contract

A robust adapter should expose provider-specific phases behind a shared interface:

1. **Preflight:** confirm browser session, auth state, selected model, provider health, and capability compatibility.
2. **Conversation acquisition:** resume an existing conversation or create a new one; enforce session affinity.
3. **Submission:** construct the provider-specific prompt/message and submit exactly once.
4. **Submission confirmation:** verify the new outbound message exists and is associated with a per-request correlation identifier or stable provider message identity.
5. **Completion:** wait for the corresponding assistant turn and distinguish streaming, generating, completed, failed, quota-limited, and interrupted states.
6. **Normalization:** extract visible text, provider metadata, citations/links, artifact references, and measured usage.
7. **Persistence:** store the canonical transcript/event state, conversation mapping, provider message identity, and recovery checkpoint.
8. **Recovery:** inspect the existing conversation and determine whether the turn completed before asking the scheduler to resume or fail it.

A generic provider interface can expose the overall operation, but these phases should remain visible in internal events and diagnostics.

## Correlation and safe retry

Text equality alone is not sufficient proof that a prompt was submitted or a reply belongs to the current request. Use a fresh opaque correlation marker where the UI permits, provider message IDs when available, conversation URL/ID, DOM ordering, and snapshot checkpoints.

Model the state transitions explicitly:

```text
accepted -> preparing -> submitted -> streaming -> completed
                   |         |             |
                   |         |             +-> failed / interrupted
                   |         +-> completion_unknown
                   +-> failed_before_submit
```

- If the system can prove no submission occurred, it may retry within bounded policy.
- If submission occurred but response is pending, continue observing the existing turn.
- If submission status is ambiguous, mark `completion_unknown`; never blindly submit the same non-idempotent request again.
- Image generation and other media creation require the same no-replay discipline.

## Session affinity and concurrency

Browser conversations are stateful. Keep a session/conversation mapping and serialize turns within one conversation unless a provider adapter has proven safe parallel semantics. Concurrency across independent profiles/conversations is controlled by provider-specific semaphores and the global scheduler.

Do not attempt to increase subscription quotas by multiplying browser sessions. Enforce operator-configured limits and provider terms.

## Streaming

A web chat UI may render incremental text without a true token stream. The adapter can emit normalized snapshots/deltas only when it can detect stable message identity and incremental changes. Otherwise it should buffer and return a non-streaming result rather than inventing token-level streaming.

Every stream must terminate with a normalized success/error outcome and preserve the distinction between client disconnect and provider cancellation.

## Usage and model semantics

- Do not fabricate prompt/completion token counts.
- Return provider usage only if the provider visibly/API-reports it and its meaning is known.
- Mark usage unavailable otherwise; Amortyx can apply its own estimated cost model separately.
- A web account's selected model may not be addressable by a stable API model ID. Report discovered selection accurately and avoid claiming a model switch occurred if it did not.
- Provider UI controls and features are versioned compatibility surfaces; retain fixtures and adapter diagnostics.

## Media capabilities

Image generation should be a separate driver/capability. It has different completion detection, artifact download, MIME/format validation, output hashing, and recovery requirements. Do not treat a text reply saying an image was generated as proof that a file exists. Store provenance and verify actual artifact bytes/dimensions.

## Generic adapter

A configurable selector/DOM adapter can support simple chat pages, but it is a fallback—not the primary implementation for complex providers. It must still implement correlation, completion state, quota detection, and safe recovery. Provider-specific adapters are justified where UI semantics require them.

### Selector overrides

Built-in presets ship generic CSS selectors that may not match every provider's DOM. Operators can override selectors and markers per provider via `[providers.overrides.<id>]` in the config file:

```toml
[providers.overrides.glm]
input_selector = "textarea"
send_selector = "button[aria-label='发送']"
response_selector = ".assistant-message-item__main"
completion_markers = ["完成", "done"]
```

All fields are optional; unset fields retain the preset defaults. The response poller tolerates a missing response element during initial render (the provider may not have created the container yet after submit).
