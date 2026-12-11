//! Shared execution runtime. HTTP, CLI, and MCP facades must call this layer.

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Semaphore;
#[derive(Clone)]
pub struct RuntimeLimits {
    pub max_chat_requests: Arc<Semaphore>,
    pub max_research_jobs: Arc<Semaphore>,
    pub max_browser_sessions: Arc<Semaphore>,
}

impl RuntimeLimits {
    pub fn new(max_chat: usize, max_research: usize, max_browser: usize) -> Self {
        Self {
            max_chat_requests: Arc::new(Semaphore::new(max_chat)),
            max_research_jobs: Arc::new(Semaphore::new(max_research)),
            max_browser_sessions: Arc::new(Semaphore::new(max_browser)),
        }
    }
}

use std::time::Duration;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use webgate_core::{Job, JobKind, WebGateError};

/// A scheduled job with its cancellation and completion channels.
pub struct ScheduledJob {
    pub job: Job,
    pub cancel: oneshot::Sender<()>,
    pub completion: oneshot::Receiver<Result<serde_json::Value, WebGateError>>,
    pub handle: Option<JoinHandle<()>>,
}

/// Bounded scheduler with per-class concurrency limits, timeouts, and cancellation.
#[derive(Clone)]
pub struct Scheduler {
    limits: RuntimeLimits,
    timeout: Duration,
}

impl Scheduler {
    pub fn new(limits: RuntimeLimits, timeout: Duration) -> Self {
        Self { limits, timeout }
    }

    /// Submit a job for execution. The returned `ScheduledJob` can be canceled or awaited.
    pub async fn submit<F, Fut>(&self, job: Job, f: F) -> Result<ScheduledJob, WebGateError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<serde_json::Value, WebGateError>> + Send + 'static,
    {
        let semaphore: Arc<Semaphore> = match job.kind {
            JobKind::ChatCompletion => self.limits.max_chat_requests.clone(),
            JobKind::Research | JobKind::Scrape | JobKind::Crawl | JobKind::Extract => {
                self.limits.max_research_jobs.clone()
            }
            JobKind::ImageGeneration => self.limits.max_browser_sessions.clone(),
        };

        let (cancel_tx, mut cancel_rx) = oneshot::channel();
        let (completion_tx, completion_rx) = oneshot::channel();

        let timeout_dur = self.timeout;
        let handle = tokio::spawn(async move {
            let permit = match semaphore.acquire().await {
                Ok(p) => p,
                Err(e) => {
                    let _ = completion_tx.send(Err(WebGateError::Upstream(format!("scheduler permit closed: {e}"))));
                    return;
                }
            };
            let _permit = permit;
            let result = tokio::select! {
                _ = &mut cancel_rx => {
                    let _ = completion_tx.send(Err(WebGateError::PolicyDenied("canceled".to_string())));
                    return;
                }
                res = tokio::time::timeout(timeout_dur, f()) => {
                    match res {
                        Ok(v) => {
                            let _ = completion_tx.send(v);
                        }
                        Err(_) => {
                            let _ = completion_tx.send(Err(WebGateError::Timeout("job timed out".to_string())));
                        }
                    }
                }
            };
            let _ = result;
        });

        Ok(ScheduledJob {
            job,
            cancel: cancel_tx,
            completion: completion_rx,
            handle: Some(handle),
        })
    }
}

/// Simple circuit breaker state for a backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

/// Tracks consecutive failures and opens/closes a circuit.
pub struct CircuitBreaker {
    state: std::sync::Mutex<CircuitState>,
    failure_count: std::sync::Mutex<u32>,
    failure_threshold: u32,
}

impl CircuitBreaker {
    pub fn new(failure_threshold: u32) -> Self {
        Self {
            state: std::sync::Mutex::new(CircuitState::Closed),
            failure_count: std::sync::Mutex::new(0),
            failure_threshold,
        }
    }

    pub fn state(&self) -> CircuitState {
        self.state.lock().unwrap().clone()
    }

    pub fn record_success(&self) {
        *self.failure_count.lock().unwrap() = 0;
        *self.state.lock().unwrap() = CircuitState::Closed;
    }

    pub fn record_failure(&self) {
        let mut count = self.failure_count.lock().unwrap();
        *count += 1;
        if *count >= self.failure_threshold {
            *self.state.lock().unwrap() = CircuitState::Open;
        }
    }

    pub fn allow(&self) -> bool {
        matches!(self.state(), CircuitState::Closed | CircuitState::HalfOpen)
    }
}

/// Persistent job store using file-based JSON storage.
#[derive(Clone)]
pub struct JobStore {
    path: PathBuf,
}

impl JobStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub async fn save(&self, job: &Job) -> Result<(), WebGateError> {
        let json = serde_json::to_string_pretty(job)
            .map_err(|e| WebGateError::Internal(format!("serialize job: {e}")))?;
        
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| WebGateError::Internal(format!("create dir: {e}")))?;
        }
        
        tokio::fs::write(&self.path, json)
            .await
            .map_err(|e| WebGateError::Internal(format!("write job: {e}")))
    }

    pub async fn load(&self) -> Result<Option<Job>, WebGateError> {
        if !self.path.exists() {
            return Ok(None);
        }
        
        let json = tokio::fs::read_to_string(&self.path)
            .await
            .map_err(|e| WebGateError::Internal(format!("read job: {e}")))?;
        
        let job: Job = serde_json::from_str(&json)
            .map_err(|e| WebGateError::Internal(format!("deserialize job: {e}")))?;
        
        Ok(Some(job))
    }
}

/// Persistent session store using file-based JSON storage.
pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub async fn save(&self, session: &webgate_core::Session) -> Result<(), WebGateError> {
        let json = serde_json::to_string_pretty(session)
            .map_err(|e| WebGateError::Internal(format!("serialize session: {e}")))?;
        
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| WebGateError::Internal(format!("create dir: {e}")))?;
        }
        
        tokio::fs::write(&self.path, json)
            .await
            .map_err(|e| WebGateError::Internal(format!("write session: {e}")))
    }

    pub async fn load(&self) -> Result<Option<webgate_core::Session>, WebGateError> {
        if !self.path.exists() {
            return Ok(None);
        }
        
        let json = tokio::fs::read_to_string(&self.path)
            .await
            .map_err(|e| WebGateError::Internal(format!("read session: {e}")))?;
        
        let session: webgate_core::Session = serde_json::from_str(&json)
            .map_err(|e| WebGateError::Internal(format!("deserialize session: {e}")))?;
        
        Ok(Some(session))
    }
}

/// Recovery manager that determines safe retry behavior based on operation state.
pub struct RecoveryManager;

impl RecoveryManager {
    /// Determines if an operation can be safely retried based on its state and submission status.
    pub fn can_retry(outcome: &webgate_core::OperationOutcome) -> bool {
        outcome.retry_safe && !outcome.remote_submitted
    }

    /// Determines if an operation requires manual intervention due to uncertain completion.
    pub fn requires_manual_review(outcome: &webgate_core::OperationOutcome) -> bool {
        matches!(outcome.state, webgate_core::OperationState::CompletionUnknown)
    }

    /// Classifies the recovery action for an operation outcome.
    pub fn recovery_action(outcome: &webgate_core::OperationOutcome) -> RecoveryAction {
        match outcome.state {
            webgate_core::OperationState::Completed => RecoveryAction::None,
            webgate_core::OperationState::FailedBeforeSubmit if outcome.retry_safe => {
                RecoveryAction::Retry
            }
            webgate_core::OperationState::Failed if outcome.retry_safe => RecoveryAction::Retry,
            webgate_core::OperationState::CompletionUnknown => RecoveryAction::ManualReview,
            webgate_core::OperationState::Canceled => RecoveryAction::None,
            _ => RecoveryAction::None,
        }
    }
}

/// Action to take during recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryAction {
    /// No action needed.
    None,
    /// Safe to retry the operation.
    Retry,
    /// Requires manual review due to uncertain completion.
    ManualReview,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::sleep;
    use webgate_core::OperationState;

    fn test_limits() -> RuntimeLimits {
        RuntimeLimits::new(1, 1, 1)
    }

    fn test_job(kind: JobKind) -> Job {
        Job {
            job_id: uuid::Uuid::new_v4(),
            kind,
            state: OperationState::Accepted,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            correlation_id: None,
            request: serde_json::json!({}),
            result: None,
            error: None,
        }
    }

    #[tokio::test]
    async fn scheduler_runs_job() {
        let scheduler = Scheduler::new(test_limits(), Duration::from_secs(5));
        let job = test_job(JobKind::ChatCompletion);
        let scheduled = scheduler
            .submit(job, || async { Ok(serde_json::json!({"ok": true})) })
            .await
            .unwrap();
        let result = scheduled.completion.await.unwrap().unwrap();
        assert_eq!(result["ok"], true);
    }

    #[tokio::test]
    async fn scheduler_timeout() {
        let scheduler = Scheduler::new(test_limits(), Duration::from_millis(50));
        let job = test_job(JobKind::ChatCompletion);
        let scheduled = scheduler
            .submit(job, || async {
                sleep(Duration::from_millis(200)).await;
                Ok(serde_json::json!({}))
            })
            .await
            .unwrap();
        let result = scheduled.completion.await.unwrap();
        assert!(matches!(result, Err(WebGateError::Timeout(_))));
    }

    #[tokio::test]
    async fn scheduler_cancellation() {
        let scheduler = Scheduler::new(test_limits(), Duration::from_secs(5));
        let job = test_job(JobKind::ChatCompletion);
        let scheduled = scheduler
            .submit(job, || async {
                sleep(Duration::from_millis(500)).await;
                Ok(serde_json::json!({}))
            })
            .await
            .unwrap();
        scheduled.cancel.send(()).unwrap();
        let result = scheduled.completion.await.unwrap();
        assert!(matches!(result, Err(WebGateError::PolicyDenied(_))));
    }

    #[test]
    fn circuit_breaker_opens_after_threshold() {
        let cb = CircuitBreaker::new(2);
        assert!(cb.allow());
        cb.record_failure();
        assert!(cb.allow());
        cb.record_failure();
        assert!(!cb.allow());
        assert_eq!(cb.state(), CircuitState::Open);
        cb.record_success();
        assert!(cb.allow());
        assert_eq!(cb.state(), CircuitState::Closed);
    }

    #[tokio::test]
    async fn job_store_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.json");
        let store = JobStore::new(path.clone());
        
        let job = test_job(JobKind::ChatCompletion);
        store.save(&job).await.unwrap();
        
        let loaded = store.load().await.unwrap();
        assert!(loaded.is_some());
        let loaded = loaded.unwrap();
        assert_eq!(loaded.job_id, job.job_id);
        assert_eq!(loaded.kind, job.kind);
    }

    #[tokio::test]
    async fn session_store_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let store = SessionStore::new(path.clone());
        
        let session = webgate_core::Session {
            session_id: uuid::Uuid::new_v4(),
            owner: "test-owner".to_string(),
            profile_key: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            metadata: serde_json::json!({}),
        };
        
        store.save(&session).await.unwrap();
        
        let loaded = store.load().await.unwrap();
        assert!(loaded.is_some());
        let loaded = loaded.unwrap();
        assert_eq!(loaded.session_id, session.session_id);
        assert_eq!(loaded.owner, session.owner);
    }

    #[test]
    fn recovery_manager_retry_safe() {
        let outcome = webgate_core::OperationOutcome::failed_before_submit("test");
        assert!(RecoveryManager::can_retry(&outcome));
        assert!(!RecoveryManager::requires_manual_review(&outcome));
        assert_eq!(RecoveryManager::recovery_action(&outcome), RecoveryAction::Retry);
    }

    #[test]
    fn recovery_manager_completion_unknown() {
        let outcome = webgate_core::OperationOutcome::completion_unknown("test");
        assert!(!RecoveryManager::can_retry(&outcome));
        assert!(RecoveryManager::requires_manual_review(&outcome));
        assert_eq!(RecoveryManager::recovery_action(&outcome), RecoveryAction::ManualReview);
    }

    #[test]
    fn recovery_manager_completed() {
        let outcome = webgate_core::OperationOutcome::completed("test");
        assert!(!RecoveryManager::can_retry(&outcome));
        assert!(!RecoveryManager::requires_manual_review(&outcome));
        assert_eq!(RecoveryManager::recovery_action(&outcome), RecoveryAction::None);
    }
}

use webgate_connectors::{ConnectorRegistry, EvidenceRecord, SearchRequest};
use webgate_core::{Citation, Evidence};

/// Research orchestrator that coordinates research jobs across connectors.
#[derive(Clone)]
pub struct ResearchOrchestrator {
    connector_registry: ConnectorRegistry,
    _job_store: JobStore,
}

impl ResearchOrchestrator {
    pub fn new(connector_registry: ConnectorRegistry, job_store: JobStore) -> Self {
        Self {
            connector_registry,
            _job_store: job_store,
        }
    }

    /// Search across all enabled connectors that support search.
    pub async fn search(
        &self,
        query: String,
        limit: Option<u32>,
    ) -> Result<Vec<EvidenceRecord>, WebGateError> {
        let mut all_results = Vec::new();
        let request = SearchRequest {
            query: query.clone(),
            limit,
            cursor: None,
        };

        // Get all connector descriptors, then fetch the actual connectors
        let descriptors = self.connector_registry.list();
        for descriptor in descriptors {
            if descriptor.enabled && descriptor.supports_search {
                if let Some(connector) = self.connector_registry.get(&descriptor.id) {
                    match connector.search(request.clone()).await {
                        Ok(results) => all_results.extend(results),
                        Err(e) => {
                            // Log error but continue with other connectors
                            eprintln!("connector {} search failed: {}", descriptor.id, e);
                        }
                    }
                }
            }
        }

        Ok(all_results)
    }

    /// Fetch evidence from a specific connector.
    pub async fn fetch(
        &self,
        connector_id: String,
        url: url::Url,
    ) -> Result<EvidenceRecord, WebGateError> {
        let connector = self
            .connector_registry
            .get(&connector_id)
            .ok_or_else(|| {
                WebGateError::BackendNotConfigured(format!(
                    "connector {connector_id} not found"
                ))
            })?;

        connector.fetch(url).await
    }

    /// Export evidence records as citations.
    pub fn export_citations(&self, records: Vec<EvidenceRecord>) -> Vec<Citation> {
        records
            .into_iter()
            .map(|record| Citation {
                citation_id: uuid::Uuid::new_v4(),
                url: record.canonical_url.to_string(),
                title: record.title,
                snippet: record.markdown,
                locator: None,
            })
            .collect()
    }

    /// Export evidence records as core Evidence types.
    pub fn export_evidence(&self, records: Vec<EvidenceRecord>) -> Vec<Evidence> {
        records
            .into_iter()
            .map(|record| Evidence {
                evidence_id: uuid::Uuid::parse_str(&record.evidence_id).unwrap_or_else(|_| uuid::Uuid::new_v4()),
                source_id: record.source_id.unwrap_or_default(),
                connector_id: record.connector_id,
                canonical_url: record.canonical_url.to_string(),
                title: record.title,
                author: record.author,
                published_at: record.published_at,
                retrieved_at: record.retrieved_at,
                content_type: record.content_type,
                markdown: record.markdown,
                content_hash: record.content_hash,
                citations: Vec::new(),
                metadata: record.metadata,
            })
            .collect()
    }
}

use webgate_core::{Artifact, ArtifactKind, Id};

/// Artifact manager for tracking and storing artifacts.
#[derive(Clone, Default)]
pub struct ArtifactManager {
    artifacts: Arc<std::sync::RwLock<std::collections::HashMap<Id, Artifact>>>,
}

impl ArtifactManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a new artifact record.
    pub fn create_artifact(
        &self,
        job_id: Id,
        kind: ArtifactKind,
        path: String,
        content_type: Option<String>,
        size_bytes: Option<u64>,
        sha256: Option<String>,
    ) -> Artifact {
        let artifact = Artifact {
            artifact_id: uuid::Uuid::new_v4(),
            job_id,
            kind,
            path,
            content_type,
            size_bytes,
            sha256,
            created_at: chrono::Utc::now().to_rfc3339(),
            metadata: serde_json::json!({}),
        };

        let mut artifacts = self.artifacts.write().unwrap();
        artifacts.insert(artifact.artifact_id.clone(), artifact.clone());

        artifact
    }

    /// Get an artifact by ID.
    pub fn get_artifact(&self, artifact_id: &Id) -> Option<Artifact> {
        let artifacts = self.artifacts.read().unwrap();
        artifacts.get(artifact_id).cloned()
    }

    /// List all artifacts for a job.
    pub fn list_artifacts_for_job(&self, job_id: &Id) -> Vec<Artifact> {
        let artifacts = self.artifacts.read().unwrap();
        artifacts
            .values()
            .filter(|a| &a.job_id == job_id)
            .cloned()
            .collect()
    }

    /// List all artifacts.
    pub fn list_all_artifacts(&self) -> Vec<Artifact> {
        let artifacts = self.artifacts.read().unwrap();
        artifacts.values().cloned().collect()
    }
}
