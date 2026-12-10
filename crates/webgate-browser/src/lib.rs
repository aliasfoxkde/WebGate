//! Browser-engine contracts. Concrete transports are implemented in later tasks.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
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
    async fn open_session(
        &self,
        request: BrowserSessionRequest,
    ) -> Result<String, WebGateError>;
    async fn close_session(&self, session_id: &str) -> Result<(), WebGateError>;
}
