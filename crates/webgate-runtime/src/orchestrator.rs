//! The shared WebGate runtime: one orchestration layer behind HTTP, CLI, and MCP.
//!
//! Chat requests route to a provider adapter; research requests route to a
//! source connector. Both share the bounded scheduler and durable stores.
//! Retrieved evidence is untrusted and is never treated as executable
//! instruction.

use std::sync::Arc;

use webgate_browser::{FetchedPage, WebFetchBackend};
use webgate_connectors::{ConnectorRegistry, EvidenceRecord, SearchRequest};
use webgate_core::evidence::{canonicalize_url, content_hash};
use webgate_core::{
    ChatCompletionChunk, ChatCompletionRequest, ImageAsset, ImageGenerationReply,
    ImageGenerationRequest, Job, JobKind, OperationState, WebGateError,
};
use webgate_providers::{ProviderRegistry, ProviderReply};

use crate::{
    ArtifactKind, ArtifactStore, CircuitBreaker, JobStore, Scheduler, SessionStore, TtlCache,
};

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
    artifacts: Option<ArtifactStore>,
    cache: TtlCache,
    web_fetch: Option<Arc<dyn WebFetchBackend>>,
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
            artifacts: None,
            cache: TtlCache::disabled(),
            web_fetch: None,
        }
    }

    /// Attach an artifact store. Generated images and uploaded artifacts are
    /// persisted here; without one, image generation returns integrity
    /// metadata only.
    pub fn with_artifacts(mut self, store: ArtifactStore) -> Self {
        self.artifacts = Some(store);
        self
    }

    /// Set the TTL cache for idempotent fetch/research reads. Zero disables.
    pub fn with_cache(mut self, cache: TtlCache) -> Self {
        self.cache = cache;
        self
    }

    /// Attach the engine-agnostic web retrieval backend (Lightpanda or an
    /// optional engine). Without one, `fetch_web` reports
    /// `BackendNotConfigured` instead of fabricating a page.
    pub fn with_web_fetch(mut self, backend: Option<Arc<dyn WebFetchBackend>>) -> Self {
        self.web_fetch = backend;
        self
    }

    /// True when a web retrieval backend is attached.
    pub fn has_web_fetch(&self) -> bool {
        self.web_fetch.is_some()
    }

    pub fn artifacts(&self) -> Option<&ArtifactStore> {
        self.artifacts.as_ref()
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
            artifacts: None,
            cache: TtlCache::disabled(),
            web_fetch: None,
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
        let permit = self.scheduler.acquire(JobKind::ChatCompletion).await;
        let provider = self.route_provider(&request.model)?;
        match provider.complete(request).await {
            Ok(reply) => {
                self.circuit_breaker.record_success();
                permit.succeed();
                Ok(reply)
            }
            Err(e) => {
                self.circuit_breaker.record_failure();
                permit.fail();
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
        let permit = self.scheduler.acquire(JobKind::ChatCompletion).await;
        let provider = self.route_provider(&request.model)?;
        match provider.stream(request).await {
            Ok(chunks) => {
                self.circuit_breaker.record_success();
                permit.succeed();
                Ok(chunks)
            }
            Err(e) => {
                self.circuit_breaker.record_failure();
                permit.fail();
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
        let permit = self.scheduler.acquire(JobKind::Research).await;
        let outcome: Result<Vec<EvidenceRecord>, WebGateError> = async {
            let connector = self.connectors.get(connector_id).ok_or_else(|| {
                WebGateError::BackendNotConfigured(format!(
                    "connector {connector_id} is not registered"
                ))
            })?;
            // Idempotent read: cache successful research results.
            let cache_key = format!("research:{connector_id}:{query}:{limit}");
            if let Some(cached) = self.cache.get(&cache_key) {
                if let Ok(records) = serde_json::from_str::<Vec<EvidenceRecord>>(&cached) {
                    return Ok(records);
                }
            }
            let records = connector
                .search(SearchRequest {
                    query: query.to_string(),
                    limit: Some(limit),
                    cursor: None,
                })
                .await?;
            let records: Vec<EvidenceRecord> = records.into_iter().map(normalize_record).collect();
            if let Ok(json) = serde_json::to_string(&records) {
                self.cache.insert(cache_key, json);
            }
            Ok(records)
        }
        .await;
        match &outcome {
            Ok(_) => permit.succeed(),
            Err(_) => permit.fail(),
        }
        outcome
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
        // Idempotent read: cache successful fetch results.
        let cache_key = format!("fetch:{connector_id}:{url}");
        if let Some(cached) = self.cache.get(&cache_key) {
            if let Ok(record) = serde_json::from_str::<EvidenceRecord>(&cached) {
                return Ok(record);
            }
        }
        let record = connector.fetch(url).await?;
        let record = normalize_record(record);
        if let Ok(json) = serde_json::to_string(&record) {
            self.cache.insert(cache_key, json);
        }
        Ok(record)
    }

    /// Fetch a public page through the web retrieval backend (Lightpanda or an
    /// optional engine). The backend is engine-agnostic; egress validation is
    /// the caller's responsibility (HTTP/MCP facades validate before calling).
    /// The raw rendered HTML is stored in `markdown` with `content_type`
    /// `text/html` because no markdown converter is available.
    pub async fn fetch_web(&self, url: url::Url) -> Result<EvidenceRecord, WebGateError> {
        let backend = self.web_fetch.as_ref().ok_or_else(|| {
            WebGateError::BackendNotConfigured(
                "web retrieval backend is not configured".to_string(),
            )
        })?;
        // Idempotent read: cache successful fetch results.
        let cache_key = format!("fetch:web:{url}");
        if let Some(cached) = self.cache.get(&cache_key) {
            if let Ok(record) = serde_json::from_str::<EvidenceRecord>(&cached) {
                return Ok(record);
            }
        }
        let backend_for_fetch = backend.clone();
        let url_str = url.as_str().to_string();
        let page = tokio::task::spawn_blocking(move || backend_for_fetch.fetch(&url_str))
            .await
            .map_err(|e| WebGateError::Upstream(format!("web fetch task failed: {e}")))??;
        let record = normalize_record(page_to_record(backend.name(), url, page));
        if let Ok(json) = serde_json::to_string(&record) {
            self.cache.insert(cache_key, json);
        }
        Ok(record)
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

    /// Generate image bytes through the provider named by the model prefix.
    /// When an artifact store is attached, bytes are persisted and the reply
    /// references the artifact; otherwise only integrity metadata is returned.
    pub async fn generate_image(
        &self,
        request: ImageGenerationRequest,
    ) -> Result<ImageGenerationReply, WebGateError> {
        let permit = self.scheduler.acquire(JobKind::ImageGeneration).await;
        let outcome: Result<ImageGenerationReply, WebGateError> = async {
            let provider = self.route_provider(&request.model)?;
            if !provider.descriptor().capabilities.image_generation {
                return Err(WebGateError::UnsupportedCapability(
                    "image generation".to_string(),
                ));
            }
            let bytes = provider.generate_image(request).await?;
            let sha256 = content_hash(&bytes);
            let size_bytes = bytes.len() as u64;
            let artifact_id = match &self.artifacts {
                Some(store) => {
                    let meta = store
                        .store(
                            None,
                            ArtifactKind::Image,
                            "generated.png",
                            "image/png",
                            bytes,
                        )
                        .await?;
                    Some(meta.artifact_id)
                }
                None => None,
            };
            Ok(ImageGenerationReply {
                images: vec![ImageAsset {
                    artifact_id,
                    content_type: "image/png".to_string(),
                    size_bytes,
                    sha256,
                }],
            })
        }
        .await;
        match &outcome {
            Ok(_) => permit.succeed(),
            Err(_) => permit.fail(),
        }
        outcome
    }

    /// Request cancellation of a durable job. Cancellation stops local work
    /// when safe; it does not imply that a remote provider action was undone.
    pub fn cancel_job(&self, job_id: uuid::Uuid) -> Result<(), WebGateError> {
        self.jobs.cancel(job_id)
    }

    /// Submit an asynchronous job. The job is inserted into the store and
    /// executed on a spawned task; poll `/v1/jobs/{id}` for the result.
    pub fn submit_job(
        &self,
        kind: JobKind,
        request: serde_json::Value,
    ) -> Result<Job, WebGateError> {
        let job = Job {
            job_id: uuid::Uuid::new_v4(),
            kind: kind.clone(),
            state: webgate_core::OperationState::Accepted,
            created_at: chrono::Utc::now().to_rfc3339(),
            updated_at: chrono::Utc::now().to_rfc3339(),
            correlation_id: None,
            request,
            result: None,
            error: None,
        };
        self.jobs.insert(job.clone());
        let runtime = self.clone();
        tokio::spawn(async move {
            let _ = runtime.run_job(job.job_id, kind).await;
        });
        Ok(job)
    }

    /// Execute a submitted job and record its outcome.
    async fn run_job(&self, job_id: uuid::Uuid, kind: JobKind) -> Result<(), String> {
        let job = match self.jobs.get(job_id) {
            Some(job) => job,
            None => return Ok(()),
        };
        // A cancellation requested before the job started stops it here.
        if job.state == OperationState::Canceled {
            return Ok(());
        }
        let result = match kind {
            JobKind::ChatCompletion => {
                let request: ChatCompletionRequest =
                    serde_json::from_value(job.request).map_err(|e| e.to_string())?;
                let reply = self.chat(request).await.map_err(|e| e.to_string())?;
                serde_json::to_value(reply).map_err(|e| e.to_string())
            }
            JobKind::Research => {
                let connector = job
                    .request
                    .get("connector")
                    .and_then(|v| v.as_str())
                    .ok_or("missing connector")?;
                let query = job
                    .request
                    .get("query")
                    .and_then(|v| v.as_str())
                    .ok_or("missing query")?;
                let limit = job
                    .request
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(10) as u32;
                let records = self
                    .research(connector, query, limit)
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(records).map_err(|e| e.to_string())
            }
            JobKind::Crawl => {
                let url = job
                    .request
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or("missing url")?;
                let url = url::Url::parse(url).map_err(|e| e.to_string())?;
                let output = self.crawl(url).await.map_err(|e| e.to_string())?;
                serde_json::to_value(output).map_err(|e| e.to_string())
            }
            JobKind::ImageGeneration => {
                let request: ImageGenerationRequest =
                    serde_json::from_value(job.request).map_err(|e| e.to_string())?;
                let reply = self
                    .generate_image(request)
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(reply).map_err(|e| e.to_string())
            }
            other => Err(format!("job kind {other:?} is not runnable")),
        };
        match result {
            Ok(value) => {
                let _ = self.jobs.update_result(job_id, value);
                Ok(())
            }
            Err(message) => {
                let _ = self.jobs.update_error(job_id, message.clone());
                Err(message)
            }
        }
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

/// Convert a fetched page into a normalized evidence record. The raw HTML is
/// stored in `markdown` with `content_type` `text/html`; the engine name is
/// recorded in metadata for provenance.
fn page_to_record(engine: &str, url: url::Url, page: FetchedPage) -> EvidenceRecord {
    EvidenceRecord {
        evidence_id: uuid::Uuid::new_v4().to_string(),
        connector_id: "web".to_string(),
        source_id: None,
        canonical_url: url,
        title: extract_html_title(&page.html),
        author: None,
        published_at: None,
        retrieved_at: chrono::Utc::now().to_rfc3339(),
        content_type: Some("text/html".to_string()),
        markdown: Some(page.html),
        content_hash: None,
        metadata: serde_json::json!({ "engine": engine }),
    }
}

/// Extract the `<title>` text from an HTML document. Returns `None` when no
/// non-empty title is present. This is a best-effort scan, not a parser.
fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_lowercase();
    let start = lower.find("<title>")? + "<title>".len();
    let rest = html.get(start..)?;
    let end = rest.to_lowercase().find("</title>")?;
    let title = rest[..end].trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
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
