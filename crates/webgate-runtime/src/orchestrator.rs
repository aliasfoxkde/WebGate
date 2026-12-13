//! The shared WebGate runtime: one orchestration layer behind HTTP, CLI, and MCP.
//!
//! Chat requests route to a provider adapter; research requests route to a
//! source connector. Both share the bounded scheduler and durable stores.
//! Retrieved evidence is untrusted and is never treated as executable
//! instruction.

use std::sync::Arc;

use webgate_connectors::{ConnectorRegistry, EvidenceRecord, SearchRequest};
use webgate_core::evidence::{canonicalize_url, content_hash};
use webgate_core::{ChatCompletionChunk, ChatCompletionRequest, JobKind, WebGateError};
use webgate_providers::{ProviderRegistry, ProviderReply};

use crate::{CircuitBreaker, JobStore, Scheduler, SessionStore};

/// The WebGate runtime. HTTP, CLI, and MCP facades must call this layer.
#[derive(Clone)]
pub struct WebGateRuntime {
    providers: ProviderRegistry,
    connectors: ConnectorRegistry,
    scheduler: Scheduler,
    jobs: JobStore,
    sessions: SessionStore,
    crawl4ai: Option<Arc<webgate_connectors::Crawl4AiClient>>,
    circuit_breaker: CircuitBreaker,
}

impl WebGateRuntime {
    pub fn new(
        providers: ProviderRegistry,
        connectors: ConnectorRegistry,
        scheduler: Scheduler,
        crawl4ai: Option<Arc<webgate_connectors::Crawl4AiClient>>,
    ) -> Self {
        Self {
            providers,
            connectors,
            scheduler,
            jobs: JobStore::default(),
            sessions: SessionStore::default(),
            crawl4ai,
            circuit_breaker: CircuitBreaker::new(5),
        }
    }

    /// Create a runtime with a pre-configured job store (e.g., file-backed).
    pub fn new_with_job_store(
        providers: ProviderRegistry,
        connectors: ConnectorRegistry,
        scheduler: Scheduler,
        crawl4ai: Option<Arc<webgate_connectors::Crawl4AiClient>>,
        jobs: JobStore,
    ) -> Self {
        Self {
            providers,
            connectors,
            scheduler,
            jobs,
            sessions: SessionStore::default(),
            crawl4ai,
            circuit_breaker: CircuitBreaker::new(5),
        }
    }

    pub fn providers(&self) -> &ProviderRegistry {
        &self.providers
    }

    pub fn connectors(&self) -> &ConnectorRegistry {
        &self.connectors
    }

    pub fn jobs(&self) -> &JobStore {
        &self.jobs
    }

    pub fn sessions(&self) -> &SessionStore {
        &self.sessions
    }

    /// Route a chat completion to the provider named by the model prefix.
    pub async fn chat(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ProviderReply, WebGateError> {
        if !self.circuit_breaker.allow() {
            return Err(WebGateError::PolicyDenied(
                "circuit breaker open: provider backend is failing".to_string(),
            ));
        }
        let _permit = self.scheduler.acquire(JobKind::ChatCompletion).await?;
        let provider = self.route_provider(&request.model)?;
        match provider.complete(request).await {
            Ok(reply) => {
                self.circuit_breaker.record_success();
                Ok(reply)
            }
            Err(e) => {
                self.circuit_breaker.record_failure();
                Err(e)
            }
        }
    }

    /// Route a streaming chat completion; returns OpenAI-compatible chunks.
    pub async fn chat_stream(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<Vec<ChatCompletionChunk>, WebGateError> {
        if !self.circuit_breaker.allow() {
            return Err(WebGateError::PolicyDenied(
                "circuit breaker open: provider backend is failing".to_string(),
            ));
        }
        let _permit = self.scheduler.acquire(JobKind::ChatCompletion).await?;
        let provider = self.route_provider(&request.model)?;
        match provider.stream(request).await {
            Ok(chunks) => {
                self.circuit_breaker.record_success();
                Ok(chunks)
            }
            Err(e) => {
                self.circuit_breaker.record_failure();
                Err(e)
            }
        }
    }

    /// Run a research search against a source connector.
    pub async fn research(
        &self,
        connector_id: &str,
        query: &str,
        limit: u32,
    ) -> Result<Vec<EvidenceRecord>, WebGateError> {
        let _permit = self.scheduler.acquire(JobKind::Research).await?;
        let connector = self.connectors.get(connector_id).ok_or_else(|| {
            WebGateError::BackendNotConfigured(format!(
                "connector {connector_id} is not registered"
            ))
        })?;
        let records = connector
            .search(SearchRequest {
                query: query.to_string(),
                limit: Some(limit),
                cursor: None,
            })
            .await?;
        Ok(records.into_iter().map(normalize_record).collect())
    }

    /// Fetch a single piece of evidence from a source connector.
    pub async fn fetch_evidence(
        &self,
        connector_id: &str,
        url: url::Url,
    ) -> Result<EvidenceRecord, WebGateError> {
        let connector = self.connectors.get(connector_id).ok_or_else(|| {
            WebGateError::BackendNotConfigured(format!(
                "connector {connector_id} is not registered"
            ))
        })?;
        let record = connector.fetch(url).await?;
        Ok(normalize_record(record))
    }

    /// Crawl a URL using the Crawl4AI sidecar.
    pub async fn crawl(
        &self,
        url: url::Url,
    ) -> Result<webgate_connectors::CrawlOutput, WebGateError> {
        let client = self.crawl4ai.as_ref().ok_or_else(|| {
            WebGateError::BackendNotConfigured("Crawl4AI sidecar is not configured".to_string())
        })?;
        client.crawl(url.as_str()).await
    }

    fn route_provider(
        &self,
        model: &str,
    ) -> Result<Arc<dyn webgate_providers::ProviderAdapter>, WebGateError> {
        self.providers.find_for_model(model).ok_or_else(|| {
            WebGateError::BackendNotConfigured(format!("no provider registered for model {model}"))
        })
    }
}

/// Normalize a connector evidence record: canonical URL, content hash from
/// markdown when missing, and trimmed retrieval timestamp.
fn normalize_record(mut record: EvidenceRecord) -> EvidenceRecord {
    if let Some(canonical) = canonicalize_url(record.canonical_url.as_ref()) {
        if let Ok(url) = url::Url::parse(&canonical) {
            record.canonical_url = url;
        }
    }
    if record.content_hash.is_none() {
        if let Some(markdown) = record.markdown.as_deref() {
            record.content_hash = Some(content_hash(markdown.as_bytes()));
        }
    }
    record.retrieved_at = record.retrieved_at.trim().to_string();
    record
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RuntimeLimits, Scheduler};
    use async_trait::async_trait;
    use std::time::Duration;
    use webgate_providers::{ProviderAdapter, ProviderCapabilities, ProviderDescriptor};

    struct EchoProvider {
        id: String,
    }

    #[async_trait]
    impl ProviderAdapter for EchoProvider {
        fn descriptor(&self) -> ProviderDescriptor {
            ProviderDescriptor {
                id: self.id.clone(),
                display_name: self.id.clone(),
                enabled: true,
                capabilities: ProviderCapabilities {
                    chat: true,
                    streaming: true,
                    ..Default::default()
                },
            }
        }
        async fn complete(
            &self,
            request: ChatCompletionRequest,
        ) -> Result<ProviderReply, WebGateError> {
            Ok(ProviderReply {
                text: format!("echo:{}", request.model),
                conversation_id: None,
                upstream_message_id: None,
                usage: None,
            })
        }
    }

    fn runtime() -> WebGateRuntime {
        let providers = ProviderRegistry::new();
        providers.register(Arc::new(EchoProvider {
            id: "echo".to_string(),
        }));
        let connectors = ConnectorRegistry::new();
        WebGateRuntime::new(
            providers,
            connectors,
            Scheduler::new(RuntimeLimits::new(4, 4, 4), Duration::from_secs(30)),
            None,
        )
    }

    fn request(model: &str) -> ChatCompletionRequest {
        ChatCompletionRequest {
            model: model.to_string(),
            messages: vec![],
            stream: false,
            temperature: None,
            top_p: None,
            max_tokens: None,
            max_completion_tokens: None,
            stop: None,
            n: None,
            user: None,
        }
    }

    #[tokio::test]
    async fn chat_routes_to_provider_by_model_prefix() {
        let rt = runtime();
        let reply = rt.chat(request("echo:gpt")).await.unwrap();
        assert_eq!(reply.text, "echo:echo:gpt");
    }

    #[tokio::test]
    async fn chat_unknown_provider_is_not_configured() {
        let rt = runtime();
        let err = rt.chat(request("unknown:model")).await.unwrap_err();
        assert!(matches!(err, WebGateError::BackendNotConfigured(_)));
    }

    #[tokio::test]
    async fn chat_stream_emits_chunks() {
        let rt = runtime();
        let chunks = rt.chat_stream(request("echo:gpt")).await.unwrap();
        assert!(!chunks.is_empty());
        assert_eq!(chunks[0].object, "chat.completion.chunk");
        assert_eq!(
            chunks[0].choices[0].delta.content.as_deref(),
            Some("echo:echo:gpt")
        );
    }

    #[tokio::test]
    async fn research_unknown_connector_is_not_configured() {
        let rt = runtime();
        let err = rt.research("missing", "query", 5).await.unwrap_err();
        assert!(matches!(err, WebGateError::BackendNotConfigured(_)));
    }
}
