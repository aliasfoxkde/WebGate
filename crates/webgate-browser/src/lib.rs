//! Browser-engine contracts and supervised transports.
//!
//! Browser and crawler engines are external runtimes. This crate defines the
//! engine-agnostic contracts plus the `agent-browser` supervisor and the
//! Lightpanda retrieval adapter, both driven through a typed subprocess seam so
//! they can be tested with deterministic fake runners.

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use webgate_core::WebGateError;

pub mod backend;
pub mod lightpanda;
pub mod optional_engine;
pub mod process;
pub mod supervisor;

pub use backend::AgentBrowserBackend;
pub use lightpanda::{FetchedPage, LightpandaConfig, LightpandaFetchAdapter};
pub use optional_engine::{OptionalEngine, OptionalEngineConfig, OptionalEngineFetchAdapter};
pub use process::{ProcessOutput, ProcessRequest, ProcessRunner, SystemProcessRunner};
pub use supervisor::{AgentBrowserConfig, AgentBrowserSupervisor, PageSnapshot};

/// Engine-agnostic one-shot page retrieval backend.
///
/// Implementations drive a headless engine CLI (Lightpanda, Ladybird, Obscura)
/// and return the raw rendered document. Deeper SSRF checks belong to the
/// retrieval orchestrator, not the backend. Keeping this trait engine-agnostic
/// means no retrieval caller hard-codes a specific browser engine.
pub trait WebFetchBackend: Send + Sync {
    /// Stable backend name for metadata and error messages.
    fn name(&self) -> &str;
    /// Fetch a URL and return its rendered document.
    fn fetch(&self, url: &str) -> Result<FetchedPage, WebGateError>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

/// Engine-agnostic browser session operations used by provider adapters and
/// retrieval. Implementations translate these into engine-specific commands.
#[async_trait]
pub trait BrowserBackend: Send + Sync {
    async fn descriptor(&self) -> Result<BrowserDescriptor, WebGateError>;
    async fn open_session(&self, request: BrowserSessionRequest) -> Result<String, WebGateError>;
    async fn close_session(&self, session_id: &str) -> Result<(), WebGateError>;
    async fn navigate(&self, session_id: &str, url: &str) -> Result<(), WebGateError>;
    async fn snapshot(&self, session_id: &str) -> Result<PageSnapshot, WebGateError>;
    async fn get_text(
        &self,
        session_id: &str,
        selector: &str,
    ) -> Result<Option<String>, WebGateError>;
    async fn fill(&self, session_id: &str, selector: &str, text: &str) -> Result<(), WebGateError>;
    async fn click(&self, session_id: &str, selector: &str) -> Result<(), WebGateError>;
    async fn wait_for(
        &self,
        session_id: &str,
        selector: &str,
        timeout: Duration,
    ) -> Result<(), WebGateError>;
}
