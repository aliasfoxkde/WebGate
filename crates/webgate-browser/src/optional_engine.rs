//! Ladybird/Obscura retrieval adapters.
//!
//! Ladybird and Obscura are optional browser backends. This adapter drives
//! their documented headless fetch CLI as a supervised subprocess through the
//! same typed [`ProcessRunner`] seam as Lightpanda. It is capability-gated:
//! when disabled, fetch reports `BackendNotConfigured` instead of spawning.
//!
//! Protocol compatibility does not prove application compatibility; these
//! backends stay opt-in and are never required runtime dependencies.

use std::sync::Arc;
use std::time::Duration;

use webgate_core::WebGateError;

use crate::process::{ProcessRequest, ProcessRunner};
use crate::{FetchedPage, WebFetchBackend};

/// Which optional engine to drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionalEngine {
    Ladybird,
    Obscura,
}

impl OptionalEngine {
    /// Default executable name for the engine.
    pub fn default_command(self) -> &'static str {
        match self {
            OptionalEngine::Ladybird => "ladybird",
            OptionalEngine::Obscura => "obscura",
        }
    }

    /// Human-readable engine name for error messages.
    pub fn name(self) -> &'static str {
        match self {
            OptionalEngine::Ladybird => "ladybird",
            OptionalEngine::Obscura => "obscura",
        }
    }
}

/// Configuration for an optional-engine fetch adapter.
#[derive(Clone, Debug)]
pub struct OptionalEngineConfig {
    pub engine: OptionalEngine,
    /// Path or name of the engine executable.
    pub command: String,
    /// Whether this backend is enabled.
    pub enabled: bool,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for OptionalEngineConfig {
    fn default() -> Self {
        Self {
            engine: OptionalEngine::Ladybird,
            command: OptionalEngine::Ladybird.default_command().to_string(),
            enabled: false,
            timeout: Duration::from_secs(30),
            max_output_bytes: 4 << 20,
        }
    }
}

/// Fetches pages via an optional engine's headless CLI.
#[derive(Clone)]
pub struct OptionalEngineFetchAdapter {
    config: OptionalEngineConfig,
    runner: Arc<dyn ProcessRunner>,
}

impl OptionalEngineFetchAdapter {
    pub fn new(config: OptionalEngineConfig, runner: Arc<dyn ProcessRunner>) -> Self {
        Self { config, runner }
    }

    pub fn config(&self) -> &OptionalEngineConfig {
        &self.config
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    /// Fetch a URL and return its rendered document. Only http(s) URLs are
    /// accepted; deeper SSRF checks belong to the retrieval orchestrator.
    pub fn fetch(&self, url: &str) -> Result<crate::lightpanda::FetchedPage, WebGateError> {
        if !self.config.enabled {
            return Err(WebGateError::BackendNotConfigured(format!(
                "{} retrieval is disabled",
                self.config.engine.name()
            )));
        }
        validate_url(url)?;
        let request = ProcessRequest::new(
            self.config.command.clone(),
            vec!["fetch".to_string(), url.to_string()],
        )
        .with_timeout(self.config.timeout)
        .with_max_output(self.config.max_output_bytes);
        let output = self.runner.run(&request)?;
        if !output.succeeded() {
            // Engines exit non-zero for navigation errors, timeouts, and
            // blocked content. Surface the engine's message honestly.
            return Err(WebGateError::Upstream(format!(
                "{} fetch failed (exit {:?}): {}",
                self.config.engine.name(),
                output.exit_code,
                output.stderr.trim()
            )));
        }
        Ok(crate::lightpanda::FetchedPage {
            url: url.to_string(),
            html: output.stdout,
        })
    }
}

fn validate_url(url: &str) -> Result<(), WebGateError> {
    match url::Url::parse(url.trim()) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => Ok(()),
        _ => Err(WebGateError::InvalidRequest(format!(
            "optional engine fetch requires an http(s) url: {url}"
        ))),
    }
}

impl WebFetchBackend for OptionalEngineFetchAdapter {
    fn name(&self) -> &str {
        self.config.engine.name()
    }

    fn fetch(&self, url: &str) -> Result<FetchedPage, WebGateError> {
        OptionalEngineFetchAdapter::fetch(self, url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessOutput;
    use std::collections::VecDeque;
    use std::sync::Mutex;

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

    fn config(engine: OptionalEngine, enabled: bool) -> OptionalEngineConfig {
        OptionalEngineConfig {
            engine,
            command: engine.default_command().to_string(),
            enabled,
            ..Default::default()
        }
    }

    #[test]
    fn disabled_adapter_reports_not_configured() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let adapter = OptionalEngineFetchAdapter::new(
            config(OptionalEngine::Ladybird, false),
            runner.clone(),
        );
        assert!(matches!(
            adapter.fetch("https://example.com/"),
            Err(WebGateError::BackendNotConfigured(_))
        ));
        assert!(runner.requests().is_empty());
    }

    #[test]
    fn ladybird_fetch_returns_html() {
        let runner = Arc::new(FakeRunner::new(vec![Ok(ProcessOutput {
            stdout: "<html><body>hi</body></html>".to_string(),
            stderr: String::new(),
            exit_code: Some(0),
        })]));
        let adapter =
            OptionalEngineFetchAdapter::new(config(OptionalEngine::Ladybird, true), runner.clone());
        let page = adapter.fetch("https://example.com/").unwrap();
        assert_eq!(page.url, "https://example.com/");
        assert_eq!(page.html, "<html><body>hi</body></html>");
        let reqs = runner.requests();
        assert_eq!(reqs[0].program, "ladybird");
        assert_eq!(reqs[0].args, vec!["fetch", "https://example.com/"]);
    }

    #[test]
    fn obscura_fetch_uses_obscura_command() {
        let runner = Arc::new(FakeRunner::new(vec![Ok(ProcessOutput {
            stdout: "<html></html>".to_string(),
            stderr: String::new(),
            exit_code: Some(0),
        })]));
        let adapter =
            OptionalEngineFetchAdapter::new(config(OptionalEngine::Obscura, true), runner.clone());
        adapter.fetch("https://example.com/").unwrap();
        assert_eq!(runner.requests()[0].program, "obscura");
    }

    #[test]
    fn fetch_rejects_non_http() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let adapter =
            OptionalEngineFetchAdapter::new(config(OptionalEngine::Ladybird, true), runner);
        assert!(matches!(
            adapter.fetch("file:///etc/passwd"),
            Err(WebGateError::InvalidRequest(_))
        ));
        assert!(matches!(
            adapter.fetch("javascript:alert(1)"),
            Err(WebGateError::InvalidRequest(_))
        ));
    }

    #[test]
    fn fetch_surfaces_engine_failure() {
        let runner = Arc::new(FakeRunner::new(vec![Ok(ProcessOutput {
            stdout: String::new(),
            stderr: "navigation timeout".to_string(),
            exit_code: Some(2),
        })]));
        let adapter =
            OptionalEngineFetchAdapter::new(config(OptionalEngine::Obscura, true), runner);
        let err = adapter.fetch("https://example.com/").unwrap_err();
        match err {
            WebGateError::Upstream(msg) => assert!(msg.contains("obscura")),
            other => panic!("unexpected error: {other:?}"),
        }
    }
}
