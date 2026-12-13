//! Production [`BrowserBackend`] implementation backed by the agent-browser supervisor.
//!
//! The supervisor methods are synchronous (they spawn subprocesses and wait).
//! This adapter bridges them into the async [`BrowserBackend`] trait using
//! `tokio::task::spawn_blocking` so the async runtime is not blocked.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use webgate_core::WebGateError;

use crate::supervisor::{AgentBrowserSupervisor, PageSnapshot};
use crate::{
    BrowserBackend, BrowserCapabilities, BrowserDescriptor, BrowserEngine, BrowserSessionRequest,
};

/// A [`BrowserBackend`] that delegates to the agent-browser supervisor.
#[derive(Clone)]
pub struct AgentBrowserBackend {
    supervisor: Arc<AgentBrowserSupervisor>,
}

impl AgentBrowserBackend {
    pub fn new(supervisor: Arc<AgentBrowserSupervisor>) -> Self {
        Self { supervisor }
    }

    pub fn supervisor(&self) -> &AgentBrowserSupervisor {
        &self.supervisor
    }
}

#[async_trait]
impl BrowserBackend for AgentBrowserBackend {
    async fn descriptor(&self) -> Result<BrowserDescriptor, WebGateError> {
        let supervisor = self.supervisor.clone();
        let version = tokio::task::spawn_blocking(move || supervisor.discover())
            .await
            .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
            .map_err(|e| WebGateError::Upstream(format!("discover failed: {e}")))?;

        Ok(BrowserDescriptor {
            engine: BrowserEngine::AgentBrowser,
            version,
            capabilities: BrowserCapabilities {
                javascript: true,
                accessibility_snapshot: true,
                persistent_profile: true,
                cookies_and_storage: true,
                ..Default::default()
            },
        })
    }

    async fn open_session(&self, request: BrowserSessionRequest) -> Result<String, WebGateError> {
        let supervisor = self.supervisor.clone();
        let profile_key = request.profile_key;
        tokio::task::spawn_blocking(move || supervisor.open_session(profile_key.as_deref()))
            .await
            .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }

    async fn close_session(&self, session_id: &str) -> Result<(), WebGateError> {
        let supervisor = self.supervisor.clone();
        let session_id = session_id.to_string();
        tokio::task::spawn_blocking(move || supervisor.close_session(&session_id))
            .await
            .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }

    async fn navigate(&self, session_id: &str, url: &str) -> Result<(), WebGateError> {
        let supervisor = self.supervisor.clone();
        let session_id = session_id.to_string();
        let url = url.to_string();
        tokio::task::spawn_blocking(move || supervisor.navigate(&session_id, &url))
            .await
            .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }

    async fn snapshot(&self, session_id: &str) -> Result<PageSnapshot, WebGateError> {
        let supervisor = self.supervisor.clone();
        let session_id = session_id.to_string();
        tokio::task::spawn_blocking(move || supervisor.snapshot(&session_id))
            .await
            .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }

    async fn get_text(
        &self,
        session_id: &str,
        selector: &str,
    ) -> Result<Option<String>, WebGateError> {
        let supervisor = self.supervisor.clone();
        let session_id = session_id.to_string();
        let selector = selector.to_string();
        tokio::task::spawn_blocking(move || supervisor.get_text(&session_id, &selector))
            .await
            .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }

    async fn fill(
        &self,
        session_id: &str,
        selector: &str,
        text: &str,
    ) -> Result<(), WebGateError> {
        let supervisor = self.supervisor.clone();
        let session_id = session_id.to_string();
        let selector = selector.to_string();
        let text = text.to_string();
        tokio::task::spawn_blocking(move || {
            supervisor.type_text(&session_id, &selector, &text)
        })
        .await
        .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }

    async fn click(&self, session_id: &str, selector: &str) -> Result<(), WebGateError> {
        let supervisor = self.supervisor.clone();
        let session_id = session_id.to_string();
        let selector = selector.to_string();
        tokio::task::spawn_blocking(move || supervisor.click(&session_id, &selector))
            .await
            .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }

    async fn wait_for(
        &self,
        session_id: &str,
        selector: &str,
        timeout: Duration,
    ) -> Result<(), WebGateError> {
        let supervisor = self.supervisor.clone();
        let session_id = session_id.to_string();
        let selector = selector.to_string();
        tokio::task::spawn_blocking(move || {
            supervisor.wait_for(&session_id, &selector, timeout)
        })
        .await
        .map_err(|e| WebGateError::Upstream(format!("backend task failed: {e}")))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{ProcessOutput, ProcessRequest, ProcessRunner};
    use crate::supervisor::AgentBrowserConfig;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct FakeRunner {
        responses: Mutex<VecDeque<Result<ProcessOutput, WebGateError>>>,
    }

    impl FakeRunner {
        fn new(responses: Vec<Result<ProcessOutput, WebGateError>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
            }
        }
    }

    impl ProcessRunner for FakeRunner {
        fn run(&self, _request: &ProcessRequest) -> Result<ProcessOutput, WebGateError> {
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(ProcessOutput {
                    exit_code: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
                }))
        }
    }

    fn ok(stdout: &str) -> Result<ProcessOutput, WebGateError> {
        Ok(ProcessOutput {
            exit_code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
        })
    }

    #[tokio::test]
    async fn descriptor_reports_agent_browser_engine() {
        let runner = Arc::new(FakeRunner::new(vec![ok("agent-browser 1.2.3")]));
        let config = AgentBrowserConfig {
            enabled: true,
            ..Default::default()
        };
        let supervisor = Arc::new(AgentBrowserSupervisor::new(config, runner));
        let backend = AgentBrowserBackend::new(supervisor);

        let desc = backend.descriptor().await.unwrap();
        assert_eq!(desc.engine, BrowserEngine::AgentBrowser);
        assert_eq!(desc.version.as_deref(), Some("agent-browser 1.2.3"));
        assert!(desc.capabilities.javascript);
        assert!(desc.capabilities.accessibility_snapshot);
    }

    #[tokio::test]
    async fn open_and_close_session() {
        let runner = Arc::new(FakeRunner::new(vec![ok("sess-42"), ok("")]));
        let config = AgentBrowserConfig {
            enabled: true,
            ..Default::default()
        };
        let supervisor = Arc::new(AgentBrowserSupervisor::new(config, runner));
        let backend = AgentBrowserBackend::new(supervisor);

        let session = backend
            .open_session(BrowserSessionRequest {
                session_id: "test".to_string(),
                profile_key: None,
                headless: true,
            })
            .await
            .unwrap();
        assert_eq!(session, "sess-42");

        backend.close_session(&session).await.unwrap();
    }

    #[tokio::test]
    async fn disabled_supervisor_reports_not_configured() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let config = AgentBrowserConfig {
            enabled: false,
            ..Default::default()
        };
        let supervisor = Arc::new(AgentBrowserSupervisor::new(config, runner));
        let backend = AgentBrowserBackend::new(supervisor);

        let err = backend
            .open_session(BrowserSessionRequest {
                session_id: "test".to_string(),
                profile_key: None,
                headless: true,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, WebGateError::BackendNotConfigured(_)));
    }
}