//! Lightpanda retrieval adapter.
//!
//! Lightpanda is the lightweight browser used for compatible public retrieval.
//! This adapter drives the documented `lightpanda fetch` CLI as a supervised
//! subprocess. It is capability-gated: when disabled, fetch reports
//! `BackendNotConfigured` instead of spawning.

use std::sync::Arc;
use std::time::Duration;

use webgate_core::WebGateError;

use crate::process::{ProcessRequest, ProcessRunner};
use crate::WebFetchBackend;

/// Configuration for the Lightpanda fetch adapter.
#[derive(Clone, Debug)]
pub struct LightpandaConfig {
    /// Path or name of the lightpanda executable.
    pub command: String,
    /// Whether Lightpanda retrieval is enabled.
    pub enabled: bool,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for LightpandaConfig {
    fn default() -> Self {
        Self {
            command: "lightpanda".to_string(),
            enabled: false,
            timeout: Duration::from_secs(30),
            max_output_bytes: 4 << 20,
        }
    }
}

/// A fetched page: the raw document body plus the final URL if reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedPage {
    pub url: String,
    pub html: String,
}

/// Fetches pages via the Lightpanda CLI.
#[derive(Clone)]
pub struct LightpandaFetchAdapter {
    config: LightpandaConfig,
    runner: Arc<dyn ProcessRunner>,
}

impl LightpandaFetchAdapter {
    pub fn new(config: LightpandaConfig, runner: Arc<dyn ProcessRunner>) -> Self {
        Self { config, runner }
    }

    pub fn config(&self) -> &LightpandaConfig {
        &self.config
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    /// Fetch a URL and return its rendered document. Only http(s) URLs are
    /// accepted; deeper SSRF checks belong to the retrieval orchestrator.
    pub fn fetch(&self, url: &str) -> Result<FetchedPage, WebGateError> {
        if !self.config.enabled {
            return Err(WebGateError::BackendNotConfigured(
                "lightpanda retrieval is disabled".to_string(),
            ));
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
            // Lightpanda exits non-zero for navigation errors, timeouts, and
            // blocked content. Surface the engine's message honestly.
            return Err(WebGateError::Upstream(format!(
                "lightpanda fetch failed (exit {:?}): {}",
                output.exit_code,
                output.stderr.trim()
            )));
        }
        Ok(FetchedPage {
            url: url.to_string(),
            html: output.stdout,
        })
    }
}

fn validate_url(url: &str) -> Result<(), WebGateError> {
    match url::Url::parse(url.trim()) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => Ok(()),
        _ => Err(WebGateError::InvalidRequest(format!(
            "lightpanda fetch requires an http(s) url: {url}"
        ))),
    }
}

impl WebFetchBackend for LightpandaFetchAdapter {
    fn name(&self) -> &str {
        "lightpanda"
    }

    fn fetch(&self, url: &str) -> Result<FetchedPage, WebGateError> {
        LightpandaFetchAdapter::fetch(self, url)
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

    fn enabled(runner: Arc<FakeRunner>) -> LightpandaFetchAdapter {
        LightpandaFetchAdapter::new(
            LightpandaConfig {
                enabled: true,
                ..Default::default()
            },
            runner,
        )
    }

    #[test]
    fn disabled_adapter_reports_not_configured() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let adapter = LightpandaFetchAdapter::new(LightpandaConfig::default(), runner.clone());
        assert!(matches!(
            adapter.fetch("https://example.com/"),
            Err(WebGateError::BackendNotConfigured(_))
        ));
        assert!(runner.requests().is_empty());
    }

    #[test]
    fn fetch_returns_html() {
        let runner = Arc::new(FakeRunner::new(vec![Ok(ProcessOutput {
            stdout: "<html><body>hi</body></html>".to_string(),
            stderr: String::new(),
            exit_code: Some(0),
        })]));
        let adapter = enabled(runner.clone());
        let page = adapter.fetch("https://example.com/").unwrap();
        assert_eq!(page.url, "https://example.com/");
        assert_eq!(page.html, "<html><body>hi</body></html>");
        let reqs = runner.requests();
        assert_eq!(reqs[0].program, "lightpanda");
        assert_eq!(reqs[0].args, vec!["fetch", "https://example.com/"]);
    }

    #[test]
    fn fetch_rejects_non_http() {
        let runner = Arc::new(FakeRunner::new(vec![]));
        let adapter = enabled(runner);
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
        let adapter = enabled(runner);
        let err = adapter.fetch("https://example.com/").unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
    }

    #[test]
    fn oversized_output_is_capped_by_runner_contract() {
        // The runner enforces max_output_bytes; the adapter trusts it. Verify
        // the adapter passes a generous cap for page bodies.
        let runner = Arc::new(FakeRunner::new(vec![Ok(ProcessOutput {
            stdout: "x".repeat(100),
            stderr: String::new(),
            exit_code: Some(0),
        })]));
        let adapter = enabled(runner.clone());
        adapter.fetch("https://example.com/").unwrap();
        assert_eq!(runner.requests()[0].max_output_bytes, 4 << 20);
    }
}
