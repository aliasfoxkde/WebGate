//! Shared execution runtime. HTTP, CLI, and MCP facades must call this layer.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Semaphore, SemaphorePermit, oneshot};
use tokio::task::JoinHandle;
use webgate_core::{Job, JobKind, WebGateError};

pub mod orchestrator;

pub use orchestrator::WebGateRuntime;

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

    /// Acquire a concurrency permit for the given job class. The returned
    /// permit must be held for the duration of the operation.
    pub async fn acquire(&self, kind: JobKind) -> Result<SemaphorePermit<'_>, WebGateError> {
        let semaphore: &Arc<Semaphore> = match kind {
            JobKind::ChatCompletion => &self.limits.max_chat_requests,
            JobKind::Research | JobKind::Scrape | JobKind::Crawl | JobKind::Extract => {
                &self.limits.max_research_jobs
            }
            JobKind::ImageGeneration => &self.limits.max_browser_sessions,
        };
        semaphore
            .acquire()
            .await
            .map_err(|e| WebGateError::Upstream(format!("scheduler permit closed: {e}")))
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
                    let _ = completion_tx.send(Err(WebGateError::Upstream(format!(
                        "scheduler permit closed: {e}"
                    ))));
                    return;
                }
            };
            let _permit = permit;
            tokio::select! {
                _ = &mut cancel_rx => {
                    let _ = completion_tx.send(Err(WebGateError::PolicyDenied("canceled".to_string())));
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
            }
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

use parking_lot::RwLock;
use std::collections::HashMap;
use webgate_core::{Id, OperationState, Session};

/// Job store. In-memory by default; [`JobStore::open`] adds write-through
/// persistence so completed jobs survive a restart.
#[derive(Clone, Default)]
pub struct JobStore {
    jobs: Arc<RwLock<HashMap<Id, Job>>>,
    root: Option<Arc<PathBuf>>,
}

impl JobStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Open a durable store rooted at `root`: existing job documents are
    /// loaded, and jobs left non-terminal by a previous process are reported
    /// failed rather than as still running.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, WebGateError> {
        let root = root.into();
        std::fs::create_dir_all(&root).map_err(|e| {
            WebGateError::Storage(format!("create job store {}: {e}", root.display()))
        })?;
        let mut jobs = HashMap::new();
        let entries = std::fs::read_dir(&root).map_err(|e| {
            WebGateError::Storage(format!("read job store {}: {e}", root.display()))
        })?;
        for entry in entries {
            let entry =
                entry.map_err(|e| WebGateError::Storage(format!("read job entry: {e}")))?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let bytes = std::fs::read(&path)
                .map_err(|e| WebGateError::Storage(format!("read {}: {e}", path.display())))?;
            let job: Job = serde_json::from_slice(&bytes)
                .map_err(|e| WebGateError::Storage(format!("parse {}: {e}", path.display())))?;
            jobs.insert(job.job_id, job);
        }
        let store = Self {
            jobs: Arc::new(RwLock::new(jobs)),
            root: Some(Arc::new(root)),
        };
        store.fail_interrupted();
        Ok(store)
    }

    /// A job that was in flight when the process died can never complete;
    /// report it failed instead of pretending it is still running.
    fn fail_interrupted(&self) {
        let interrupted: Vec<Id> = self
            .jobs
            .read()
            .iter()
            .filter(|(_, job)| {
                matches!(
                    job.state,
                    OperationState::Accepted
                        | OperationState::Submitted
                        | OperationState::Streaming
                )
            })
            .map(|(job_id, _)| *job_id)
            .collect();
        for job_id in interrupted {
            let _ = self.update_error(
                job_id,
                "runtime restarted while the job was in flight".to_string(),
            );
        }
    }

    /// Write one job document atomically when the store is durable.
    fn persist(&self, job: &Job) {
        let Some(root) = &self.root else {
            return;
        };
        let path = root.join(format!("{}.json", job.job_id));
        let temp = root.join(format!("{}.json.tmp", job.job_id));
        let encoded = match serde_json::to_vec_pretty(job) {
            Ok(encoded) => encoded,
            Err(error) => {
                eprintln!("webgate: failed to encode job {}: {error}", job.job_id);
                return;
            }
        };
        if let Err(error) =
            std::fs::write(&temp, encoded).and_then(|()| std::fs::rename(&temp, &path))
        {
            eprintln!("webgate: failed to persist job {}: {error}", job.job_id);
        }
    }

    pub fn insert(&self, job: Job) {
        self.persist(&job);
        self.jobs.write().insert(job.job_id, job);
    }

    pub fn get(&self, job_id: Id) -> Option<Job> {
        self.jobs.read().get(&job_id).cloned()
    }

    pub fn update_state(&self, job_id: Id, state: OperationState) -> Result<(), WebGateError> {
        let snapshot = {
            let mut jobs = self.jobs.write();
            let job = jobs
                .get_mut(&job_id)
                .ok_or_else(|| WebGateError::InvalidRequest(format!("job not found: {job_id}")))?;
            job.state = state;
            job.updated_at = chrono::Utc::now().to_rfc3339();
            job.clone()
        };
        self.persist(&snapshot);
        Ok(())
    }

    pub fn update_result(&self, job_id: Id, result: serde_json::Value) -> Result<(), WebGateError> {
        let snapshot = {
            let mut jobs = self.jobs.write();
            let job = jobs
                .get_mut(&job_id)
                .ok_or_else(|| WebGateError::InvalidRequest(format!("job not found: {job_id}")))?;
            job.result = Some(result);
            job.state = OperationState::Completed;
            job.updated_at = chrono::Utc::now().to_rfc3339();
            job.clone()
        };
        self.persist(&snapshot);
        Ok(())
    }

    pub fn update_error(&self, job_id: Id, error: String) -> Result<(), WebGateError> {
        let snapshot = {
            let mut jobs = self.jobs.write();
            let job = jobs
                .get_mut(&job_id)
                .ok_or_else(|| WebGateError::InvalidRequest(format!("job not found: {job_id}")))?;
            job.error = Some(error);
            job.state = OperationState::Failed;
            job.updated_at = chrono::Utc::now().to_rfc3339();
            job.clone()
        };
        self.persist(&snapshot);
        Ok(())
    }

    pub fn list(&self) -> Vec<Job> {
        self.jobs.read().values().cloned().collect()
    }
}

/// In-memory session store for browser/provider session tracking.
#[derive(Clone, Default)]
pub struct SessionStore {
    sessions: Arc<RwLock<HashMap<Id, Session>>>,
}

impl SessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, session: Session) {
        self.sessions.write().insert(session.session_id, session);
    }

    pub fn get(&self, session_id: Id) -> Option<Session> {
        self.sessions.read().get(&session_id).cloned()
    }

    pub fn remove(&self, session_id: Id) -> Option<Session> {
        self.sessions.write().remove(&session_id)
    }

    pub fn list(&self) -> Vec<Session> {
        self.sessions.read().values().cloned().collect()
    }
}

/// Recovery state machine for conservative remote submission handling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryDecision {
    /// Safe to retry: operation failed before remote submission.
    RetrySafe,
    /// Do not retry: remote submission status is unknown.
    DoNotRetry,
    /// Operation completed successfully.
    Completed,
}

/// Determines recovery action based on operation outcome.
pub fn determine_recovery(outcome: &webgate_core::OperationOutcome) -> RecoveryDecision {
    match outcome.state {
        OperationState::Completed => RecoveryDecision::Completed,
        OperationState::FailedBeforeSubmit if outcome.retry_safe => RecoveryDecision::RetrySafe,
        OperationState::CompletionUnknown => RecoveryDecision::DoNotRetry,
        _ if outcome.remote_submitted => RecoveryDecision::DoNotRetry,
        _ => RecoveryDecision::RetrySafe,
    }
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

    #[test]
    fn job_store_insert_and_get() {
        let store = JobStore::new();
        let job = test_job(JobKind::ChatCompletion);
        let job_id = job.job_id;
        store.insert(job);
        let retrieved = store.get(job_id).unwrap();
        assert_eq!(retrieved.job_id, job_id);
        assert_eq!(retrieved.kind, JobKind::ChatCompletion);
    }

    #[test]
    fn job_store_update_state() {
        let store = JobStore::new();
        let job = test_job(JobKind::Research);
        let job_id = job.job_id;
        store.insert(job);
        store
            .update_state(job_id, OperationState::Submitted)
            .unwrap();
        let updated = store.get(job_id).unwrap();
        assert_eq!(updated.state, OperationState::Submitted);
    }

    #[test]
    fn job_store_update_result() {
        let store = JobStore::new();
        let job = test_job(JobKind::ChatCompletion);
        let job_id = job.job_id;
        store.insert(job);
        store
            .update_result(job_id, serde_json::json!({"response": "test"}))
            .unwrap();
        let updated = store.get(job_id).unwrap();
        assert_eq!(updated.state, OperationState::Completed);
        assert!(updated.result.is_some());
    }

    #[test]
    fn job_store_update_error() {
        let store = JobStore::new();
        let job = test_job(JobKind::ChatCompletion);
        let job_id = job.job_id;
        store.insert(job);
        store
            .update_error(job_id, "test error".to_string())
            .unwrap();
        let updated = store.get(job_id).unwrap();
        assert_eq!(updated.state, OperationState::Failed);
        assert_eq!(updated.error, Some("test error".to_string()));
    }

    #[test]
    fn job_store_persists_and_reloads() {
        let root = std::env::temp_dir().join(format!("webgate-jobs-{}", uuid::Uuid::new_v4()));
        let store = JobStore::open(&root).unwrap();
        let job = test_job(JobKind::Research);
        let job_id = job.job_id;
        store.insert(job);
        store
            .update_result(job_id, serde_json::json!({"ok": true}))
            .unwrap();
        drop(store);

        let reopened = JobStore::open(&root).unwrap();
        let recovered = reopened.get(job_id).unwrap();
        assert_eq!(recovered.state, OperationState::Completed);
        assert_eq!(recovered.result, Some(serde_json::json!({"ok": true})));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn job_store_fails_in_flight_jobs_after_restart() {
        let root = std::env::temp_dir().join(format!("webgate-jobs-{}", uuid::Uuid::new_v4()));
        let store = JobStore::open(&root).unwrap();
        let job = test_job(JobKind::Research);
        let job_id = job.job_id;
        store.insert(job);
        store.update_state(job_id, OperationState::Submitted).unwrap();
        drop(store);

        let reopened = JobStore::open(&root).unwrap();
        let recovered = reopened.get(job_id).unwrap();
        assert_eq!(recovered.state, OperationState::Failed);
        assert!(recovered.error.unwrap().contains("restarted"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn session_store_insert_and_get() {
        let store = SessionStore::new();
        let session = Session {
            session_id: uuid::Uuid::new_v4(),
            owner: "test-owner".to_string(),
            profile_key: Some("profile-1".to_string()),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            metadata: serde_json::json!({}),
        };
        let session_id = session.session_id;
        store.insert(session);
        let retrieved = store.get(session_id).unwrap();
        assert_eq!(retrieved.session_id, session_id);
        assert_eq!(retrieved.owner, "test-owner");
    }

    #[test]
    fn session_store_remove() {
        let store = SessionStore::new();
        let session = Session {
            session_id: uuid::Uuid::new_v4(),
            owner: "test-owner".to_string(),
            profile_key: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            metadata: serde_json::json!({}),
        };
        let session_id = session.session_id;
        store.insert(session);
        let removed = store.remove(session_id).unwrap();
        assert_eq!(removed.session_id, session_id);
        assert!(store.get(session_id).is_none());
    }

    #[test]
    fn recovery_decision_completed() {
        let outcome = webgate_core::OperationOutcome::completed("done");
        assert_eq!(determine_recovery(&outcome), RecoveryDecision::Completed);
    }

    #[test]
    fn recovery_decision_retry_safe() {
        let outcome = webgate_core::OperationOutcome::failed_before_submit("bad request");
        assert_eq!(determine_recovery(&outcome), RecoveryDecision::RetrySafe);
    }

    #[test]
    fn recovery_decision_do_not_retry() {
        let outcome = webgate_core::OperationOutcome::completion_unknown("timeout");
        assert_eq!(determine_recovery(&outcome), RecoveryDecision::DoNotRetry);
    }
}
