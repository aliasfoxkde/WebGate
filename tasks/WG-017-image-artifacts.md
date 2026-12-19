# WG-017 — Image generation and artifact workflow

Priority: P2 · Status: done · Depends on WG-005, WG-009.

## Scope

Implement image generation via OpenAI-compatible provider and artifact storage workflow.

## Work

- OpenAI-compatible image generation provider (DALL-E, local Stable Diffusion, etc.).
- Image artifact storage with content hashing and metadata.
- Artifact upload/download/delete endpoints.
- Retention controls for artifacts.

## Acceptance

- Image generation provider creates images via OpenAI-compatible API.
- Generated images are stored as artifacts with content hashes.
- Artifact endpoints support upload, download, delete, and listing.
- Retention controls manage artifact lifecycle.
- Tests cover image generation, artifact storage, and retention.

## Implementation

- `crates/webgate-providers/src/openai_image.rs`: OpenAiImageProvider, OpenAiImageConfig.
- `crates/webgate-runtime/src/artifact.rs`: ArtifactStore, ArtifactKind.
- `crates/webgate-api/src/lib.rs`: /v1/images/generations, /v1/artifacts endpoints.
- Tests cover image generation and artifact workflow.