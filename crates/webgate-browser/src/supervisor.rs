//! Supervision of the `agent-browser` CLI as the primary browser-control surface.
//!
//! The supervisor never shells out through a shell and never interpolates
//! untrusted text into a command string; every operation is a typed request
//! translated into an argument vector. Engine availability is discovered at
//! runtime and the supervisor degrades honestly when the engine is absent.

use std::sync::Arc;
use std::time::Duration;

use webgate_core::WebGateError;

use async_trait::async_trait;

use crate::process::{ProcessOutput, ProcessRequest, ProcessRunner};
use crate::{
    BrowserBackend, BrowserCapabilities, BrowserDescriptor, BrowserEngine, BrowserSessionRequest,
};

/// Configuration for the agent-browser supervisor.
#[derive(Clone, Debug)]
pub struct AgentBrowserConfig {
    /// Path or name of the agent-browser executable.
    pub command: String,
    /// Whether the supervisor is enabled. When false, operations report
    /// `BackendNotConfigured` rather than attempting to spawn.
    pub enabled: bool,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    /// Dedicated profile directory for persistent sessions, if any.
    pub profile_dir: Option<String>,
}

impl Default for AgentBrowserConfig {
    fn default() -> Self {
        Self {
            command: "agent-browser".to_string(),
            enabled: false,
            timeout: Duration::from_secs(30),
            max_output_bytes: 1 << 20,
            profile_dir: None,
        }
    }
}

/// An accessibility-tree snapshot returned by the engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageSnapshot {
    pub url: Option<String>,
    pub title: Option<String>,
    pub tree: String,
}

/// Supervises agent-browser subprocesses.
#[derive(Clone)]
pub struct AgentBrowserSupervisor {
    config: AgentBrowserConfig,
    runner: Arc<dyn ProcessRunner>,
}

impl AgentBrowserSupervisor {
    pub fn new(config: AgentBrowserConfig, runner: Arc<dyn ProcessRunner>) -> Self {
        Self { config, runner }
    }

    pub fn config(&self) -> &AgentBrowserConfig {
        &self.config
    }

    /// Discover the engine version. Returns `Ok(None)` when the engine is not
    /// installed or does not respond, so callers can degrade honestly.
    pub fn discover(&self) -> Result<Option<String>, WebGateError> {
        if !self.config.enabled {
            return Ok(None);
        }
        let output = self.run(&["--version"])?;
        if !output.succeeded() {
            return Ok(None);
        }
        let version = output.stdout.trim().to_string();
        Ok(if version.is_empty() {
            None
        } else {
            Some(version)
        })
    }

    /// Synchronous descriptor view used by tests and non-async callers.
    pub fn descriptor_sync(&self) -> Result<crate::BrowserDescriptor, WebGateError> {
        Ok(crate::BrowserDescriptor {
            engine: crate::BrowserEngine::AgentBrowser,
            version: self.discover()?,
            capabilities: crate::BrowserCapabilities {
                cdp: false,
                webdriver_bidi: false,
                javascript: true,
                accessibility_snapshot: true,
                persistent_profile: self.config.profile_dir.is_some(),
                ..Default::default()
            },
        })
    }

    /// Open a session and return its id. The engine assigns the id; this is a
    /// thin wrapper that requests a new session.
    pub fn open_session(&self, profile_key: Option<&str>) -> Result<String, WebGateError> {
        self.ensure_enabled()?;
        let profile = self.session_profile(profile_key);
        let mut args: Vec<&str> = vec!["session", "open"];
        if let Some(p) = profile.as_deref() {
            args.push("--profile");
            args.push(p);
        }
        let output = self.run(&args)?;
        self.expect_success(&output, "open session")?;
        let session_id = output.stdout.trim().to_string();
        if session_id.is_empty() {
            return Err(WebGateError::Upstream(
                "agent-browser open session returned no id".to_string(),
            ));
        }
        Ok(session_id)
    }

    pub fn close_session(&self, session_id: &str) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        let output = self.run(&["session", "close", session_id])?;
        self.expect_success(&output, "close session")?;
        Ok(())
    }

    pub fn navigate(&self, session_id: &str, url: &str) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        validate_url(url)?;
        let output = self.run(&["navigate", "--session", session_id, url])?;
        self.expect_success(&output, "navigate")?;
        Ok(())
    }

    /// Capture an accessibility snapshot of the current page.
    pub fn snapshot(&self, session_id: &str) -> Result<PageSnapshot, WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        let output = self.run(&["snapshot", "--session", session_id])?;
        self.expect_success(&output, "snapshot")?;
        Ok(PageSnapshot {
            url: None,
            title: None,
            tree: output.stdout,
        })
    }

    pub fn click(&self, session_id: &str, selector: &str) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        validate_selector(selector)?;
        let output = self.run(&["click", "--session", session_id, selector])?;
        self.expect_success(&output, "click")?;
        Ok(())
    }

    pub fn type_text(
        &self,
        session_id: &str,
        selector: &str,
        text: &str,
    ) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        validate_selector(selector)?;
        // Text is passed as a discrete argument, never through a shell.
        let output = self.run(&["type", "--session", session_id, selector, text])?;
        self.expect_success(&output, "type")?;
        Ok(())
    }

    pub fn get_text(
        &self,
        session_id: &str,
        selector: &str,
    ) -> Result<Option<String>, WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        validate_selector(selector)?;
        let output = self.run(&["text", "--session", session_id, selector])?;
        self.expect_success(&output, "get text")?;
        let text = output.stdout.trim();
        Ok(if text.is_empty() {
            None
        } else {
            Some(text.to_string())
        })
    }

    pub fn wait_for(
        &self,
        session_id: &str,
        selector: &str,
        timeout: Duration,
    ) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        validate_selector(selector)?;
        let timeout_arg = timeout.as_secs().to_string();
        let output = self.run(&[
            "wait",
            "--session",
            session_id,
            "--timeout",
            &timeout_arg,
            selector,
        ])?;
        self.expect_success(&output, "wait")?;
        Ok(())
    }

    fn session_profile(&self, profile_key: Option<&str>) -> Option<String> {
        match profile_key {
            Some(key) => Some(key.to_string()),
            None => self.config.profile_dir.clone(),
        }
    }

    fn ensure_enabled(&self) -> Result<(), WebGateError> {
        if self.config.enabled {
            Ok(())
        } else {
            Err(WebGateError::BackendNotConfigured(
                "agent-browser supervisor is disabled".to_string(),
            ))
        }
    }

    fn run(&self, args: &[&str]) -> Result<ProcessOutput, WebGateError> {
        let request = ProcessRequest::new(
            self.config.command.clone(),
            args.iter().map(|s| s.to_string()).collect(),
        )
        .with_timeout(self.config.timeout)
        .with_max_output(self.config.max_output_bytes);
        self.runner.run(&request)
    }

    fn expect_success(&self, output: &ProcessOutput, op: &str) -> Result<(), WebGateError> {
        if output.succeeded() {
            Ok(())
        } else {
            Err(WebGateError::Upstream(format!(
                "agent-browser {op} failed (exit {:?}): {}",
                output.exit_code,
                output.stderr.trim()
            )))
        }
    }
}

/// Session ids are engine-generated tokens; reject anything that could be
/// confused for a flag or contain control characters.
fn validate_session_id(id: &str) -> Result<(), WebGateError> {
    if id.is_empty()
        || id.starts_with('-')
        || id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(WebGateError::InvalidRequest(format!(
            "invalid session id: {id:?}"
        )));
    }
    Ok(())
}

fn validate_selector(selector: &str) -> Result<(), WebGateError> {
    if selector.is_empty() || selector.chars().any(|c| c.is_control()) {
        return Err(WebGateError::InvalidRequest("invalid selector".to_string()));
    }
    Ok(())
}

fn validate_url(url: &str) -> Result<(), WebGateError> {
    match url::Url::parse(url) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => Ok(()),
        _ => Err(WebGateError::InvalidRequest(format!("invalid url: {url}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessOutput;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// Scripted runner: returns queued outputs in order, records requests.
    struct FakeRunner {
        responses: Mutex<VecDeque<Result<ProcessOutput, WebGateError>>>,
        requests: Mutex<Vec<ProcessRequest>>,
    }

    impl FakeRunner {
        fn new(responses: Vec<Result<ProcessOutput, WebGateError>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                requests: Mutex::new(Vec::new()),
            }
        }
        fn requests(&self) -> Vec<ProcessRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl ProcessRunner for FakeRunner {
        fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, WebGateError> {
            self.requests.lock().unwrap().push(request.clone());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(ProcessOutput {
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: Some(0),
                }))
        }
    }

    fn ok(stdout: &str) -> Result<ProcessOutput, WebGateError> {
        Ok(ProcessOutput {
            stdout: stdout.to_string(),
            stderr: String::new(),
            exit_code: Some(0),
        })
    }

    fn enabled_supervisor(runner: Arc<FakeRunner>) -> AgentBrowserSupervisor {
        AgentBrowserSupervisor::new(
            AgentBrowserConfig {
                enabled: true,
                ..Default::default()
            },
            runner,
        )
    }

    #[test]
    fn disabled_supervisor_reports_not_configured() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let supervisor = AgentBrowserSupervisor::new(AgentBrowserConfig::default(), runner.clone());
        assert!(matches!(
            supervisor.open_session(None),
            Err(WebGateError::BackendNotConfigured(_))
        ));
        assert!(supervisor.discover().unwrap().is_none());
        assert!(runner.requests().is_empty());
    }

    #[test]
    fn discover_returns_version() {
        let runner = Arc::new(FakeRunner::new(vec![ok("agent-browser 1.2.3")]));
        let supervisor = enabled_supervisor(runner.clone());
        assert_eq!(
            supervisor.discover().unwrap().as_deref(),
            Some("agent-browser 1.2.3")
        );
        let reqs = runner.requests();
        assert_eq!(reqs[0].program, "agent-browser");
        assert_eq!(reqs[0].args, vec!["--version"]);
    }

    #[test]
    fn open_session_returns_id_and_passes_profile() {
        let runner = Arc::new(FakeRunner::new(vec![ok("sess-42")]));
        let supervisor = enabled_supervisor(runner.clone());
        let id = supervisor.open_session(Some("work")).unwrap();
        assert_eq!(id, "sess-42");
        let reqs = runner.requests();
        assert_eq!(reqs[0].args, vec!["session", "open", "--profile", "work"]);
    }

    #[test]
    fn navigate_builds_safe_args() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = enabled_supervisor(runner.clone());
        supervisor
            .navigate("sess-1", "https://example.com/")
            .unwrap();
        let reqs = runner.requests();
        assert_eq!(
            reqs[0].args,
            vec!["navigate", "--session", "sess-1", "https://example.com/"]
        );
    }

    #[test]
    fn navigate_rejects_non_http_and_bad_session() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let supervisor = enabled_supervisor(runner);
        assert!(matches!(
            supervisor.navigate("sess-1", "file:///etc/passwd"),
            Err(WebGateError::InvalidRequest(_))
        ));
        assert!(matches!(
            supervisor.navigate("--flag", "https://example.com/"),
            Err(WebGateError::InvalidRequest(_))
        ));
    }

    #[test]
    fn type_text_passes_text_as_discrete_arg() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = enabled_supervisor(runner.clone());
        supervisor
            .type_text("sess-1", "#prompt", "hello world; rm -rf /")
            .unwrap();
        let reqs = runner.requests();
        // The dangerous text is a single argument, not shell-interpolated.
        assert_eq!(reqs[0].args[4], "hello world; rm -rf /");
    }

    #[test]
    fn upstream_failure_is_reported() {
        let runner = Arc::new(FakeRunner::new(vec![Ok(ProcessOutput {
            stdout: String::new(),
            stderr: "engine crashed".to_string(),
            exit_code: Some(1),
        })]));
        let supervisor = enabled_supervisor(runner);
        let err = supervisor
            .navigate("sess-1", "https://example.com/")
            .unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
    }

    #[test]
    fn configured_timeout_is_passed_to_runner() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = AgentBrowserSupervisor::new(
            AgentBrowserConfig {
                enabled: true,
                timeout: Duration::from_secs(7),
                ..Default::default()
            },
            runner.clone(),
        );
        supervisor
            .navigate("sess-1", "https://example.com/")
            .unwrap();
        assert_eq!(runner.requests()[0].timeout, Duration::from_secs(7));
    }

    #[test]
    fn runner_timeout_error_is_propagated() {
        let runner = Arc::new(FakeRunner::new(vec![Err(WebGateError::Timeout(
            "timed out".to_string(),
        ))]));
        let supervisor = enabled_supervisor(runner);
        let err = supervisor
            .navigate("sess-1", "https://example.com/")
            .unwrap_err();
        assert!(matches!(err, WebGateError::Timeout(_)));
    }

    #[test]
    fn open_session_with_empty_output_is_error() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = enabled_supervisor(runner);
        let err = supervisor.open_session(None).unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
    }

    #[test]
    fn discover_with_empty_output_degrades_to_none() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = enabled_supervisor(runner);
        assert_eq!(supervisor.discover().unwrap(), None);
    }

    #[test]
    fn close_session_builds_safe_args() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = enabled_supervisor(runner.clone());
        supervisor.close_session("sess-1").unwrap();
        assert_eq!(
            runner.requests()[0].args,
            vec!["session", "close", "sess-1"]
        );
    }

    #[test]
    fn close_session_rejects_flag_like_id() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let supervisor = enabled_supervisor(runner);
        assert!(matches!(
            supervisor.close_session("--flag"),
            Err(WebGateError::InvalidRequest(_))
        ));
    }
}

/// Async `BrowserBackend` view over the synchronous supervisor, so provider
/// adapters can drive agent-browser through the engine-agnostic trait.
/// Subprocess calls are blocking; they run on the blocking pool.
#[async_trait]
impl BrowserBackend for AgentBrowserSupervisor {
    async fn descriptor(&self) -> Result<BrowserDescriptor, WebGateError> {
        let version = self.discover()?;
        Ok(BrowserDescriptor {
            engine: BrowserEngine::AgentBrowser,
            version,
            capabilities: BrowserCapabilities {
                cdp: false,
                webdriver_bidi: false,
                javascript: true,
                accessibility_snapshot: true,
                persistent_profile: self.config.profile_dir.is_some(),
                ..Default::default()
            },
        })
    }

    async fn open_session(&self, request: BrowserSessionRequest) -> Result<String, WebGateError> {
        self.open_session(request.profile_key.as_deref())
    }

    async fn close_session(&self, session_id: &str) -> Result<(), WebGateError> {
        self.close_session(session_id)
    }

    async fn navigate(&self, session_id: &str, url: &str) -> Result<(), WebGateError> {
        self.navigate(session_id, url)
    }

    async fn snapshot(&self, session_id: &str) -> Result<PageSnapshot, WebGateError> {
        self.snapshot(session_id)
    }

    async fn get_text(
        &self,
        session_id: &str,
        selector: &str,
    ) -> Result<Option<String>, WebGateError> {
        self.get_text(session_id, selector)
    }

    async fn fill(&self, session_id: &str, selector: &str, text: &str) -> Result<(), WebGateError> {
        self.type_text(session_id, selector, text)
    }

    async fn click(&self, session_id: &str, selector: &str) -> Result<(), WebGateError> {
        self.click(session_id, selector)
    }

    async fn wait_for(
        &self,
        session_id: &str,
        selector: &str,
        timeout: Duration,
    ) -> Result<(), WebGateError> {
        self.wait_for(session_id, selector, timeout)
    }
}

#[cfg(test)]
mod backend_tests {
    use super::*;
    use crate::process::ProcessOutput;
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
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: Some(0),
                }))
        }
    }

    fn ok(stdout: &str) -> Result<ProcessOutput, WebGateError> {
        Ok(ProcessOutput {
            stdout: stdout.to_string(),
            stderr: String::new(),
            exit_code: Some(0),
        })
    }

    #[test]
    fn backend_open_and_fill_roundtrip() {
        let supervisor = AgentBrowserSupervisor::new(
            AgentBrowserConfig {
                enabled: true,
                ..Default::default()
            },
            Arc::new(FakeRunner::new(vec![ok("sess-7"), ok("")])),
        );
        let id = supervisor.open_session(Some("work")).unwrap();
        assert_eq!(id, "sess-7");
        supervisor.type_text("sess-7", "#prompt", "hello").unwrap();
    }

    #[test]
    fn backend_descriptor_reports_engine() {
        let supervisor = AgentBrowserSupervisor::new(
            AgentBrowserConfig {
                enabled: true,
                ..Default::default()
            },
            Arc::new(FakeRunner::new(vec![ok("agent-browser 1.2.3")])),
        );
        let descriptor = supervisor.descriptor_sync().unwrap();
        assert!(matches!(descriptor.engine, BrowserEngine::AgentBrowser));
        assert_eq!(descriptor.version.as_deref(), Some("agent-browser 1.2.3"));
    }
}
