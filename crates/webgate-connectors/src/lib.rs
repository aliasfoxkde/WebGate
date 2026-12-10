//! Source connectors and normalized research evidence.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use url::Url;
use webgate_core::WebGateError;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectorDescriptor {
    pub id: String,
    pub display_name: String,
    pub enabled: bool,
    pub supports_search: bool,
    pub supports_fetch: bool,
    pub supports_crawl: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvidenceRecord {
    pub evidence_id: String,
    pub connector_id: String,
    pub source_id: Option<String>,
    pub canonical_url: Url,
    pub title: Option<String>,
    pub author: Option<String>,
    pub published_at: Option<String>,
    pub retrieved_at: String,
    pub content_type: Option<String>,
    pub markdown: Option<String>,
    pub content_hash: Option<String>,
    pub metadata: serde_json::Value,
}

#[async_trait]
pub trait SourceConnector: Send + Sync {
    fn descriptor(&self) -> ConnectorDescriptor;
    async fn search(&self, request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError>;
    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError>;
}
