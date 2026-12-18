//! Supervision of the `agent-browser` CLI as the primary browser-control surface.
//!
//! The supervisor never shells out through a shell and never interpolates
//! untrusted text into a command string; every operation is a typed request
//! translated into an argument vector. Engine availability is discovered at
//! runtime and the supervisor degrades honestly when the engine is absent.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use webgate_core::WebGateError;

use crate::process::{ProcessOutput, ProcessRequest, ProcessRunner};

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
}

impl Default for AgentBrowserConfig {
    fn default() -> Self {
        Self {
            command: "agent-browser".to_string(),
            enabled: false,
            timeout: Duration::from_secs(30),
            max_output_bytes: 1 << 20,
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

    /// Open a session and return its name. agent-browser sessions are named
    /// and created implicitly on first use; a stable name derived from the
    /// profile key gives each provider an isolated, reusable browser state
    /// (cookies and storage persist while the engine daemon lives). The
    /// engine is probed with `session list` so an absent engine fails here
    /// rather than mid-conversation.
    pub fn open_session(&self, profile_key: Option<&str>) -> Result<String, WebGateError> {
        self.ensure_enabled()?;
        let output = self.run(&["session", "list", "--json"])?;
        self.expect_success(&output, "session list")?;
        Ok(self.session_name(profile_key))
    }

    pub fn close_session(&self, session_id: &str) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        let output = self.run(&["close", "--session", session_id])?;
        self.expect_success(&output, "close session")?;
        Ok(())
    }

    /// Clear and fill an input element.
    pub fn fill(&self, session_id: &str, selector: &str, text: &str) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        validate_selector(selector)?;
        // Text is passed as a discrete argument, never through a shell.
        let output = self.run(&["fill", "--session", session_id, selector, text])?;
        self.expect_success(&output, "fill")?;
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
        let output = self.run(&["get", "text", selector, "--session", session_id])?;
        self.expect_success(&output, "get text")?;
        let text = output.stdout.trim();
        Ok(if text.is_empty() {
            None
        } else {
            Some(text.to_string())
        })
    }

    /// Wait for a selector to appear. The engine's default wait timeout
    /// applies; the configured process timeout caps the subprocess.
    pub fn wait_for(
        &self,
        session_id: &str,
        selector: &str,
        _timeout: Duration,
    ) -> Result<(), WebGateError> {
        self.ensure_enabled()?;
        validate_session_id(session_id)?;
        validate_selector(selector)?;
        let output = self.run(&["wait", selector, "--session", session_id])?;
        self.expect_success(&output, "wait")?;
        Ok(())
    }

    fn session_name(&self, profile_key: Option<&str>) -> String {
        match profile_key {
            Some(key) => format!("webgate-{}", sanitize_session_component(key)),
            None => {
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                format!("webgate-{}-{nanos}", std::process::id())
            }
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

/// Map a profile key to a safe session-name component: ASCII alphanumeric
/// plus `-`/`_`; anything else becomes `-`. The `webgate-` prefix guarantees
/// the name never starts with `-`.
fn sanitize_session_component(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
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
    fn open_session_probes_engine_and_returns_stable_name() {
        let runner = Arc::new(FakeRunner::new(vec![ok("{\"success\":true}")]));
        let supervisor = enabled_supervisor(runner.clone());
        let id = supervisor.open_session(Some("work")).unwrap();
        assert_eq!(id, "webgate-work");
        let reqs = runner.requests();
        assert_eq!(reqs[0].args, vec!["session", "list", "--json"]);
    }

    #[test]
    fn open_session_without_profile_returns_unique_name() {
        let runner = Arc::new(FakeRunner::new(vec![ok("{}"), ok("{}")]));
        let supervisor = enabled_supervisor(runner);
        let a = supervisor.open_session(None).unwrap();
        let b = supervisor.open_session(None).unwrap();
        assert!(a.starts_with("webgate-") && b.starts_with("webgate-"));
        assert_ne!(a, b);
    }

    #[test]
    fn open_session_reports_engine_failure() {
        let runner = Arc::new(FakeRunner::new(vec![Ok(ProcessOutput {
            stdout: String::new(),
            stderr: "engine crashed".to_string(),
            exit_code: Some(1),
        })]));
        let supervisor = enabled_supervisor(runner);
        let err = supervisor.open_session(None).unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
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
            vec!["close", "--session", "sess-1"]
        );
    }

    #[test]
    fn fill_passes_text_as_discrete_arg() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = enabled_supervisor(runner.clone());
        supervisor
            .fill("sess-1", "#prompt", "hello; rm -rf /")
            .unwrap();
        assert_eq!(runner.requests()[0].args[4], "hello; rm -rf /");
    }

    #[test]
    fn wait_builds_safe_args() {
        let runner = Arc::new(FakeRunner::new(vec![ok("")]));
        let supervisor = enabled_supervisor(runner.clone());
        supervisor
            .wait_for("sess-1", "#prompt", Duration::from_secs(5))
            .unwrap();
        assert_eq!(
            runner.requests()[0].args,
            vec!["wait", "#prompt", "--session", "sess-1"]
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
