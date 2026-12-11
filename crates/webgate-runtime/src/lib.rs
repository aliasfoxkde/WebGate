//! Shared execution runtime. HTTP, CLI, and MCP facades must call this layer.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinHandle;
use webgate_core::{Job, JobKind, WebGateError};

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
}
