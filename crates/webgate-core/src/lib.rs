//! Provider-neutral domain types shared across WebGate crates.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub mod audit;
pub mod evidence;
pub mod policy;

#[derive(Debug, Error)]
pub enum WebGateError {
    #[error("unsupported capability: {0}")]
    UnsupportedCapability(String),
    #[error("backend is not configured: {0}")]
    BackendNotConfigured(String),
    #[error("operation timed out: {0}")]
    Timeout(String),
    #[error("remote completion status is unknown: {0}")]
    CompletionUnknown(String),
    #[error("policy denied operation: {0}")]
    PolicyDenied(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("upstream error: {0}")]
    Upstream(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub stream: bool,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub max_tokens: Option<u32>,
    pub max_completion_tokens: Option<u32>,
    pub stop: Option<Value>,
    pub n: Option<u32>,
    pub user: Option<String>,
}

/// One streamed delta in an OpenAI-compatible chat completion stream.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatCompletionChunk {
    pub id: String,
    pub object: String,
    pub created: u64,
    pub model: String,
    pub choices: Vec<ChunkChoice>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChunkChoice {
    pub index: u32,
    pub delta: ChunkDelta,
    pub finish_reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChunkDelta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

impl ChatCompletionChunk {
    /// Build a single chunk carrying `content` (and optionally `role`).
    pub fn delta(
        id: &str,
        model: &str,
        role: Option<&str>,
        content: Option<&str>,
        finish_reason: Option<&str>,
    ) -> Self {
        Self {
            id: id.to_string(),
            object: "chat.completion.chunk".to_string(),
            created: now_unix_secs(),
            model: model.to_string(),
            choices: vec![ChunkChoice {
                index: 0,
                delta: ChunkDelta {
                    role: role.map(str::to_string),
                    content: content.map(str::to_string),
                },
                finish_reason: finish_reason.map(str::to_string),
            }],
        }
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelObject {
    pub id: String,
    pub object: String,
    pub created: u64,
    pub owned_by: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelListResponse {
    pub object: String,
    pub data: Vec<ModelObject>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenAiError {
    pub message: String,
    #[serde(rename = "type")]
    pub error_type: String,
    pub code: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenAiErrorEnvelope {
    pub error: OpenAiError,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Accepted,
    Submitted,
    Streaming,
    Completed,
    FailedBeforeSubmit,
    Failed,
    Canceled,
    CompletionUnknown,
}

/// Unique identifier for a request, job, or operation.
pub type Id = uuid::Uuid;

/// Capability flags a provider or connector can declare.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Capabilities {
    pub chat: bool,
    pub streaming: bool,
    pub search: bool,
    pub fetch: bool,
    pub crawl: bool,
    pub extract: bool,
    pub image_generation: bool,
    pub reference_images: bool,
    pub file_upload: bool,
    pub file_download: bool,
    pub conversation_resume: bool,
    pub usage_reporting: bool,
}

/// Normalized evidence record from a source connector or retrieval backend.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub evidence_id: Id,
    pub source_id: String,
    pub connector_id: String,
    pub canonical_url: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub published_at: Option<String>,
    pub retrieved_at: String,
    pub content_type: Option<String>,
    pub markdown: Option<String>,
    pub content_hash: Option<String>,
    pub citations: Vec<Citation>,
    pub metadata: Value,
}

/// A citation extracted from or associated with evidence.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Citation {
    pub citation_id: Id,
    pub url: String,
    pub title: Option<String>,
    pub snippet: Option<String>,
    pub locator: Option<String>,
}

/// An artifact produced by a browser, crawler, or provider operation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Artifact {
    pub artifact_id: Id,
    pub job_id: Id,
    pub kind: ArtifactKind,
    pub path: String,
    pub content_type: Option<String>,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub created_at: String,
    pub metadata: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Screenshot,
    Pdf,
    Html,
    Markdown,
    RawPage,
    Image,
    Audio,
    Video,
    Other,
}

/// A durable job tracked by the runtime.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub job_id: Id,
    pub kind: JobKind,
    pub state: OperationState,
    pub created_at: String,
    pub updated_at: String,
    pub correlation_id: Option<String>,
    pub request: Value,
    pub result: Option<Value>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    ChatCompletion,
    Research,
    Scrape,
    Crawl,
    Extract,
    ImageGeneration,
}

/// A browser or provider session identity.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub session_id: Id,
    pub owner: String,
    pub profile_key: Option<String>,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub metadata: Value,
}

/// Outcome of an operation, including remote submission safety.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OperationOutcome {
    pub state: OperationState,
    pub remote_submitted: bool,
    pub retry_safe: bool,
    pub message: Option<String>,
}

impl OperationOutcome {
    pub fn completed(message: impl Into<String>) -> Self {
        Self {
            state: OperationState::Completed,
            remote_submitted: true,
            retry_safe: false,
            message: Some(message.into()),
        }
    }

    pub fn failed_before_submit(message: impl Into<String>) -> Self {
        Self {
            state: OperationState::FailedBeforeSubmit,
            remote_submitted: false,
            retry_safe: true,
            message: Some(message.into()),
        }
    }

    pub fn completion_unknown(message: impl Into<String>) -> Self {
        Self {
            state: OperationState::CompletionUnknown,
            remote_submitted: true,
            retry_safe: false,
            message: Some(message.into()),
        }
    }
}

/// Constant-time string comparison for secret/token checks. Avoids leaking
/// token prefixes through comparison timing.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut acc = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        acc |= x ^ y;
    }
    acc == 0
}

/// Request for provider-backed image generation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageGenerationRequest {
    pub model: String,
    pub prompt: String,
    #[serde(default)]
    pub n: Option<u32>,
    pub size: Option<String>,
}

/// One generated image. Bytes live in the artifact store; the reply carries
/// only the artifact reference and integrity metadata.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageAsset {
    pub artifact_id: Option<Id>,
    pub content_type: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageGenerationReply {
    pub images: Vec<ImageAsset>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_state_serializes_snake_case() {
        let state = OperationState::FailedBeforeSubmit;
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(json, "\"failed_before_submit\"");
        let parsed: OperationState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, state);
    }

    #[test]
    fn evidence_roundtrips() {
        let evidence = Evidence {
            evidence_id: uuid::Uuid::new_v4(),
            source_id: "src-1".to_string(),
            connector_id: "conn-1".to_string(),
            canonical_url: "https://example.com".to_string(),
            title: Some("Example".to_string()),
            author: None,
            published_at: Some("2026-01-01T00:00:00Z".to_string()),
            retrieved_at: "2026-01-02T00:00:00Z".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("# Example".to_string()),
            content_hash: Some("abc123".to_string()),
            citations: vec![],
            metadata: serde_json::json!({"key": "value"}),
        };
        let json = serde_json::to_string(&evidence).unwrap();
        let parsed: Evidence = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.evidence_id, evidence.evidence_id);
        assert_eq!(parsed.canonical_url, "https://example.com");
    }

    #[test]
    fn outcome_retry_safety() {
        let ok = OperationOutcome::completed("done");
        assert!(ok.remote_submitted);
        assert!(!ok.retry_safe);

        let fail = OperationOutcome::failed_before_submit("bad request");
        assert!(!fail.remote_submitted);
        assert!(fail.retry_safe);

        let unknown = OperationOutcome::completion_unknown("timeout");
        assert!(unknown.remote_submitted);
        assert!(!unknown.retry_safe);
    }
}
