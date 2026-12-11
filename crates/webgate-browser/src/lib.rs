//! Browser-engine contracts. Concrete transports are implemented in later tasks.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Mutex;
use webgate_core::WebGateError;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserEngine {
    AgentBrowser,
    Lightpanda,
    Chromium,
    Ladybird,
    Obscura,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BrowserCapabilities {
    pub cdp: bool,
    pub webdriver_bidi: bool,
    pub javascript: bool,
    pub accessibility_snapshot: bool,
    pub persistent_profile: bool,
    pub cookies_and_storage: bool,
    pub file_upload: bool,
    pub file_download: bool,
    pub screenshot: bool,
    pub pdf: bool,
    pub frames_and_tabs: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrowserDescriptor {
    pub engine: BrowserEngine,
    pub version: Option<String>,
    pub capabilities: BrowserCapabilities,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrowserSessionRequest {
    pub session_id: String,
    pub profile_key: Option<String>,
    pub headless: bool,
}

#[async_trait]
pub trait BrowserBackend: Send + Sync {
    async fn descriptor(&self) -> Result<BrowserDescriptor, WebGateError>;
    async fn open_session(&self, request: BrowserSessionRequest) -> Result<String, WebGateError>;
    async fn close_session(&self, session_id: &str) -> Result<(), WebGateError>;
}

/// Configuration for the agent-browser supervisor.
#[derive(Clone, Debug)]
pub struct SupervisorConfig {
    pub binary_path: Option<PathBuf>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            binary_path: None,
            timeout: Duration::from_secs(30),
            max_output_bytes: 10 * 1024 * 1024, // 10 MB
        }
    }
}

/// Supervises agent-browser subprocess execution and session lifecycle.
pub struct AgentBrowserSupervisor {
    config: SupervisorConfig,
    sessions: Arc<Mutex<HashMap<String, SessionState>>>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct SessionState {
    session_id: String,
    profile_key: Option<String>,
    created_at: String,
}

impl AgentBrowserSupervisor {
    pub fn new(config: SupervisorConfig) -> Self {
        Self {
            config,
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Discovers the agent-browser binary and checks its version.
    pub async fn discover(&self) -> Result<BrowserDescriptor, WebGateError> {
        let binary = self.find_binary().await?;
        let version = self.check_version(&binary).await?;
        
        Ok(BrowserDescriptor {
            engine: BrowserEngine::AgentBrowser,
            version: Some(version),
            capabilities: BrowserCapabilities {
                cdp: true,
                webdriver_bidi: false,
                javascript: true,
                accessibility_snapshot: true,
                persistent_profile: true,
                cookies_and_storage: true,
                file_upload: true,
                file_download: true,
                screenshot: true,
                pdf: true,
                frames_and_tabs: true,
            },
        })
    }

    /// Finds the agent-browser binary.
    async fn find_binary(&self) -> Result<PathBuf, WebGateError> {
        if let Some(path) = &self.config.binary_path {
            if path.exists() {
                return Ok(path.clone());
            }
            return Err(WebGateError::BackendNotConfigured(format!(
                "agent-browser binary not found at {:?}",
                path
            )));
        }

        // Try to find in PATH
        let output = Command::new("which")
            .arg("agent-browser")
            .output()
            .await
            .map_err(|e| WebGateError::BackendNotConfigured(format!("which failed: {e}")))?;

        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Ok(PathBuf::from(path));
            }
        }

        Err(WebGateError::BackendNotConfigured(
            "agent-browser binary not found in PATH".to_string(),
        ))
    }

    /// Checks the agent-browser version.
    async fn check_version(&self, binary: &PathBuf) -> Result<String, WebGateError> {
        let output = tokio::time::timeout(
            self.config.timeout,
            Command::new(binary)
                .arg("--version")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output(),
        )
        .await
        .map_err(|_| WebGateError::Timeout("version check timed out".to_string()))?
        .map_err(|e| WebGateError::Upstream(format!("version check failed: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WebGateError::Upstream(format!(
                "version check failed: {stderr}"
            )));
        }

        let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(version)
    }

    /// Executes an agent-browser command with timeout and output limits.
    async fn execute_command(&self, args: &[&str]) -> Result<String, WebGateError> {
        let binary = self.find_binary().await?;
        
        let mut cmd = Command::new(binary);
        cmd.args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let output = tokio::time::timeout(self.config.timeout, cmd.output())
            .await
            .map_err(|_| WebGateError::Timeout("command timed out".to_string()))?
            .map_err(|e| WebGateError::Upstream(format!("command failed: {e}")))?;

        if output.stdout.len() > self.config.max_output_bytes {
            return Err(WebGateError::Upstream(format!(
                "output exceeded {} bytes",
                self.config.max_output_bytes
            )));
        }

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WebGateError::Upstream(format!("command failed: {stderr}")));
        }

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(stdout)
    }

    /// Creates a new session.
    pub async fn create_session(&self, request: BrowserSessionRequest) -> Result<String, WebGateError> {
        let mut sessions = self.sessions.lock().await;
        
        if sessions.contains_key(&request.session_id) {
            return Err(WebGateError::InvalidRequest(format!(
                "session {} already exists",
                request.session_id
            )));
        }

        let mut args = vec!["session", "create", "--id", &request.session_id];
        if let Some(profile) = &request.profile_key {
            args.push("--profile");
            args.push(profile);
        }
        if request.headless {
            args.push("--headless");
        }

        self.execute_command(&args).await?;

        sessions.insert(
            request.session_id.clone(),
            SessionState {
                session_id: request.session_id.clone(),
                profile_key: request.profile_key.clone(),
                created_at: chrono::Utc::now().to_rfc3339(),
            },
        );

        Ok(request.session_id)
    }

    /// Closes a session.
    pub async fn close_session(&self, session_id: &str) -> Result<(), WebGateError> {
        let mut sessions = self.sessions.lock().await;
        
        if !sessions.contains_key(session_id) {
            return Err(WebGateError::InvalidRequest(format!(
                "session {} not found",
                session_id
            )));
        }

        self.execute_command(&["session", "close", "--id", session_id])
            .await?;

        sessions.remove(session_id);
        Ok(())
    }

    /// Navigates to a URL in a session.
    pub async fn navigate(&self, session_id: &str, url: &str) -> Result<(), WebGateError> {
        self.execute_command(&["navigate", "--session", session_id, "--url", url])
            .await?;
        Ok(())
    }

    /// Takes an accessibility snapshot of the current page.
    pub async fn accessibility_snapshot(&self, session_id: &str) -> Result<String, WebGateError> {
        let output = self
            .execute_command(&["accessibility", "snapshot", "--session", session_id])
            .await?;
        Ok(output)
    }
}

/// Configuration for the Lightpanda fetch adapter.
#[derive(Clone, Debug)]
pub struct LightpandaConfig {
    pub binary_path: Option<PathBuf>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for LightpandaConfig {
    fn default() -> Self {
        Self {
            binary_path: None,
            timeout: Duration::from_secs(60),
            max_output_bytes: 50 * 1024 * 1024, // 50 MB
        }
    }
}

/// Lightpanda fetch adapter for lightweight public web content retrieval.
pub struct LightpandaAdapter {
    config: LightpandaConfig,
}

impl LightpandaAdapter {
    pub fn new(config: LightpandaConfig) -> Self {
        Self { config }
    }

    /// Discovers the Lightpanda binary and checks its version.
    async fn discover(&self) -> Result<BrowserDescriptor, WebGateError> {
        let binary = self.find_binary().await?;
        let version = self.check_version(&binary).await?;
        
        Ok(BrowserDescriptor {
            engine: BrowserEngine::Lightpanda,
            version: Some(version),
            capabilities: BrowserCapabilities {
                cdp: false,
                webdriver_bidi: false,
                javascript: true,
                accessibility_snapshot: false,
                persistent_profile: false,
                cookies_and_storage: false,
                file_upload: false,
                file_download: false,
                screenshot: false,
                pdf: false,
                frames_and_tabs: false,
            },
        })
    }

    /// Finds the Lightpanda binary.
    async fn find_binary(&self) -> Result<PathBuf, WebGateError> {
        if let Some(path) = &self.config.binary_path {
            if path.exists() {
                return Ok(path.clone());
            }
            return Err(WebGateError::BackendNotConfigured(format!(
                "lightpanda binary not found at {:?}",
                path
            )));
        }

        // Try to find in PATH
        let output = Command::new("which")
            .arg("lightpanda")
            .output()
            .await
            .map_err(|e| WebGateError::BackendNotConfigured(format!("which failed: {e}")))?;

        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Ok(PathBuf::from(path));
            }
        }

        Err(WebGateError::BackendNotConfigured(
            "lightpanda binary not found in PATH".to_string(),
        ))
    }

    /// Checks the Lightpanda version.
    async fn check_version(&self, binary: &PathBuf) -> Result<String, WebGateError> {
        let output = tokio::time::timeout(
            self.config.timeout,
            Command::new(binary)
                .arg("--version")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output(),
        )
        .await
        .map_err(|_| WebGateError::Timeout("version check timed out".to_string()))?
        .map_err(|e| WebGateError::Upstream(format!("version check failed: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WebGateError::Upstream(format!(
                "version check failed: {stderr}"
            )));
        }

        let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(version)
    }

    /// Fetches a URL using Lightpanda.
    pub async fn fetch(&self, url: &str) -> Result<String, WebGateError> {
        let binary = self.find_binary().await?;
        
        let mut cmd = Command::new(binary);
        cmd.arg("--url")
            .arg(url)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let output = tokio::time::timeout(self.config.timeout, cmd.output())
            .await
            .map_err(|_| WebGateError::Timeout("fetch timed out".to_string()))?
            .map_err(|e| WebGateError::Upstream(format!("fetch failed: {e}")))?;

        if output.stdout.len() > self.config.max_output_bytes {
            return Err(WebGateError::Upstream(format!(
                "output exceeded {} bytes",
                self.config.max_output_bytes
            )));
        }

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WebGateError::Upstream(format!("fetch failed: {stderr}")));
        }

        let html = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(html)
    }
}

#[async_trait]
impl BrowserBackend for LightpandaAdapter {
    async fn descriptor(&self) -> Result<BrowserDescriptor, WebGateError> {
        self.discover().await
    }

    async fn open_session(&self, _request: BrowserSessionRequest) -> Result<String, WebGateError> {
        Err(WebGateError::UnsupportedCapability(
            "lightpanda does not support persistent sessions".to_string(),
        ))
    }

    async fn close_session(&self, _session_id: &str) -> Result<(), WebGateError> {
        Err(WebGateError::UnsupportedCapability(
            "lightpanda does not support persistent sessions".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn supervisor_config_defaults() {
        let config = SupervisorConfig::default();
        assert_eq!(config.timeout, Duration::from_secs(30));
        assert_eq!(config.max_output_bytes, 10 * 1024 * 1024);
        assert!(config.binary_path.is_none());
    }

    #[tokio::test]
    async fn supervisor_session_tracking() {
        let config = SupervisorConfig {
            binary_path: Some(PathBuf::from("/nonexistent/agent-browser")),
            timeout: Duration::from_secs(5),
            max_output_bytes: 1024,
        };
        let supervisor = AgentBrowserSupervisor::new(config);
        
        let sessions = supervisor.sessions.lock().await;
        assert!(sessions.is_empty());
    }

    #[tokio::test]
    async fn lightpanda_config_defaults() {
        let config = LightpandaConfig::default();
        assert_eq!(config.timeout, Duration::from_secs(60));
        assert_eq!(config.max_output_bytes, 50 * 1024 * 1024);
        assert!(config.binary_path.is_none());
    }

    #[tokio::test]
    async fn lightpanda_unsupported_session() {
        let config = LightpandaConfig {
            binary_path: Some(PathBuf::from("/nonexistent/lightpanda")),
            timeout: Duration::from_secs(5),
            max_output_bytes: 1024,
        };
        let adapter = LightpandaAdapter::new(config);
        
        let request = BrowserSessionRequest {
            session_id: "test".to_string(),
            profile_key: None,
            headless: true,
        };
        
        let result = adapter.open_session(request).await;
        assert!(matches!(result, Err(WebGateError::UnsupportedCapability(_))));
    }
}
