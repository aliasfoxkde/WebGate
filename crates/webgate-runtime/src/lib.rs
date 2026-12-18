//! Shared execution runtime. HTTP, CLI, and MCP facades must call this layer.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use webgate_core::{Job, JobKind, WebGateError};

pub mod artifact;
pub mod budget;
pub mod cache;
pub mod orchestrator;

pub use artifact::{ArtifactKind, ArtifactMeta, ArtifactStore};
pub use budget::{AdaptiveLimiter, AdaptivePermit, WorkloadBudgets, WorkloadLimiters};
pub use cache::TtlCache;
pub use orchestrator::WebGateRuntime;

#[derive(Clone)]
pub struct RuntimeLimits {
    pub chat: AdaptiveLimiter,
    pub research: AdaptiveLimiter,
    pub browser: AdaptiveLimiter,
}

impl RuntimeLimits {
    /// Fixed upper bounds with a minimum of one; budgets refine the minimums.
    pub fn new(max_chat: usize, max_research: usize, max_browser: usize) -> Self {
        Self::from_budgets(&WorkloadBudgets {
            chat: (1, max_chat),
            research: (1, max_research),
            browser: (1, max_browser),
        })
    }

    /// Build limits from per-workload budget bounds.
    pub fn from_budgets(budgets: &WorkloadBudgets) -> Self {
        let limiters = budgets.limiters();
        Self {
            chat: limiters.chat,
            research: limiters.research,
            browser: limiters.browser,
        }
    }

    /// The limiter for a job class.
    pub fn for_kind(&self, kind: JobKind) -> &AdaptiveLimiter {
        match kind {
            JobKind::ChatCompletion => &self.chat,
            JobKind::Research | JobKind::Scrape | JobKind::Crawl | JobKind::Extract => {
                &self.research
            }
            JobKind::ImageGeneration => &self.browser,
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
    pub async fn acquire(&self, kind: JobKind) -> AdaptivePermit {
        self.limits.for_kind(kind).acquire().await
    }

    /// Submit a job for execution. The returned `ScheduledJob` can be canceled or awaited.
    pub async fn submit<F, Fut>(&self, job: Job, f: F) -> Result<ScheduledJob, WebGateError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<serde_json::Value, WebGateError>> + Send + 'static,
    {
        let limiter = self.limits.for_kind(job.kind.clone()).clone();

        let (cancel_tx, mut cancel_rx) = oneshot::channel();
        let (completion_tx, completion_rx) = oneshot::channel();

        let timeout_dur = self.timeout;
        let handle = tokio::spawn(async move {
            let _permit = limiter.acquire().await;
            tokio::select! {
                _ = &mut cancel_rx => {
                    let _ = completion_tx.send(Err(WebGateError::PolicyDenied("canceled".to_string())));
                    limiter.record_failure();
                }
                res = tokio::time::timeout(timeout_dur, f()) => {
                    match res {
                        Ok(Ok(v)) => {
                            limiter.record_success();
                            let _ = completion_tx.send(Ok(v));
                        }
                        Ok(Err(e)) => {
                            limiter.record_failure();
                            let _ = completion_tx.send(Err(e));
                        }
                        Err(_) => {
                            limiter.record_failure();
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
#[derive(Clone)]
pub struct CircuitBreaker {
    state: std::sync::Arc<std::sync::Mutex<CircuitState>>,
    failure_count: std::sync::Arc<std::sync::Mutex<u32>>,
    failure_threshold: u32,
}

impl CircuitBreaker {
    pub fn new(failure_threshold: u32) -> Self {
        Self {
            state: std::sync::Arc::new(std::sync::Mutex::new(CircuitState::Closed)),
            failure_count: std::sync::Arc::new(std::sync::Mutex::new(0)),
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
use std::path::PathBuf;
use webgate_core::{Id, OperationState, Session};

/// Job store with optional file-backed persistence.
#[derive(Clone)]
pub struct JobStore {
    jobs: Arc<RwLock<HashMap<Id, Job>>>,
    path: Option<PathBuf>,
}

impl Default for JobStore {
    fn default() -> Self {
        Self {
            jobs: Arc::new(RwLock::new(HashMap::new())),
            path: None,
        }
    }
}

impl JobStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a job store that persists to the given path.
    pub fn new_with_path(path: PathBuf) -> Self {
        let jobs = Arc::new(RwLock::new(HashMap::new()));
        // Load existing jobs from file if it exists.
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(job_list) = serde_json::from_str::<Vec<Job>>(&content) {
                let mut map = jobs.write();
                for job in job_list {
                    map.insert(job.job_id, job);
                }
            }
        }
        Self {
            jobs,
            path: Some(path),
        }
    }

    pub fn insert(&self, job: Job) {
        let mut jobs = self.jobs.write();
        jobs.insert(job.job_id, job);
        self.persist_locked(&jobs);
    }

    pub fn get(&self, job_id: Id) -> Option<Job> {
        self.jobs.read().get(&job_id).cloned()
    }

    pub fn update_state(&self, job_id: Id, state: OperationState) -> Result<(), WebGateError> {
        let mut jobs = self.jobs.write();
        let job = jobs
            .get_mut(&job_id)
            .ok_or_else(|| WebGateError::InvalidRequest(format!("job not found: {job_id}")))?;
        job.state = state;
        job.updated_at = chrono::Utc::now().to_rfc3339();
        self.persist_locked(&jobs);
        Ok(())
    }

    pub fn update_result(&self, job_id: Id, result: serde_json::Value) -> Result<(), WebGateError> {
        let mut jobs = self.jobs.write();
        let job = jobs
            .get_mut(&job_id)
            .ok_or_else(|| WebGateError::InvalidRequest(format!("job not found: {job_id}")))?;
        job.result = Some(result);
        job.state = OperationState::Completed;
        job.updated_at = chrono::Utc::now().to_rfc3339();
        self.persist_locked(&jobs);
        Ok(())
    }

    pub fn update_error(&self, job_id: Id, error: String) -> Result<(), WebGateError> {
        let mut jobs = self.jobs.write();
        let job = jobs
            .get_mut(&job_id)
            .ok_or_else(|| WebGateError::InvalidRequest(format!("job not found: {job_id}")))?;
        job.error = Some(error);
        job.state = OperationState::Failed;
        job.updated_at = chrono::Utc::now().to_rfc3339();
        self.persist_locked(&jobs);
        Ok(())
    }

    /// Request cancellation of a job. Cancellation stops local work when safe;
    /// it does not imply that a remote provider action was undone.
    pub fn cancel(&self, job_id: Id) -> Result<(), WebGateError> {
        self.update_state(job_id, OperationState::Canceled)
    }

    pub fn list(&self) -> Vec<Job> {
        self.jobs.read().values().cloned().collect()
    }

    /// Persist the current job map to the file. Must be called with the write lock held.
    fn persist_locked(&self, jobs: &HashMap<Id, Job>) {
        if let Some(path) = &self.path {
            let job_list: Vec<Job> = jobs.values().cloned().collect();
            if let Ok(json) = serde_json::to_string_pretty(&job_list) {
                let _ = std::fs::write(path, json);
            }
        }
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

    /// Get a session only when it belongs to `owner`. Returns `None` for
    /// unknown sessions and for sessions owned by another identity.
    pub fn get_for_owner(&self, session_id: Id, owner: &str) -> Option<Session> {
        self.sessions
            .read()
            .get(&session_id)
            .filter(|s| s.owner == owner)
            .cloned()
    }

    /// Remove a session only when it belongs to `owner`.
    pub fn remove_for_owner(&self, session_id: Id, owner: &str) -> Option<Session> {
        let mut sessions = self.sessions.write();
        match sessions.get(&session_id) {
            Some(s) if s.owner == owner => sessions.remove(&session_id),
            _ => None,
        }
    }

    /// List sessions belonging to `owner`.
    pub fn list_for_owner(&self, owner: &str) -> Vec<Session> {
        self.sessions
            .read()
            .values()
            .filter(|s| s.owner == owner)
            .cloned()
            .collect()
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
    fn session_store_owner_scoping() {
        let store = SessionStore::new();
        let alice = Session {
            session_id: uuid::Uuid::new_v4(),
            owner: "alice".to_string(),
            profile_key: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            metadata: serde_json::json!({}),
        };
        let bob = Session {
            session_id: uuid::Uuid::new_v4(),
            owner: "bob".to_string(),
            profile_key: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            metadata: serde_json::json!({}),
        };
        store.insert(alice.clone());
        store.insert(bob.clone());
        assert!(store.get_for_owner(alice.session_id, "alice").is_some());
        assert!(store.get_for_owner(alice.session_id, "bob").is_none());
        assert_eq!(store.list_for_owner("alice").len(), 1);
        assert!(store.remove_for_owner(alice.session_id, "bob").is_none());
        assert!(store.get(alice.session_id).is_some());
        assert!(store.remove_for_owner(alice.session_id, "alice").is_some());
        assert!(store.get(alice.session_id).is_none());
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
