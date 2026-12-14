//! Source connectors and normalized research evidence.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use url::Url;
use webgate_core::WebGateError;

pub mod crawl4ai;
pub mod github;
pub mod http;
pub mod reddit;
pub mod rss;
pub mod x;

pub use crawl4ai::{Crawl4AiClient, Crawl4AiConfig, CrawlOutput};
pub use github::{GitHubConfig, GitHubConnector};
pub use http::{HttpClient, HttpResponse, ReqwestClient};
pub use reddit::{RedditConfig, RedditConnector};
pub use rss::{RssConfig, RssConnector};
pub use x::{XConfig, XConnector};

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

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;

/// Registry of enabled source connectors keyed by connector id.
#[derive(Clone, Default)]
pub struct ConnectorRegistry {
    connectors: Arc<RwLock<HashMap<String, Arc<dyn SourceConnector>>>>,
}

impl ConnectorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, connector: Arc<dyn SourceConnector>) {
        let descriptor = connector.descriptor();
        if !descriptor.enabled {
            return;
        }
        self.connectors
            .write()
            .insert(descriptor.id.clone(), connector);
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn SourceConnector>> {
        self.connectors.read().get(id).cloned()
    }

    pub fn list(&self) -> Vec<ConnectorDescriptor> {
        self.connectors
            .read()
            .values()
            .map(|c| c.descriptor())
            .collect()
    }
}

/// Simple in-memory search index over evidence records.
///
/// Supports keyword search (case-insensitive substring match on title and
/// markdown) and returns results ranked by relevance (title match > body
/// match). This is a lightweight local-first index; no external vector DB
/// required.
#[derive(Clone, Default)]
pub struct LocalSearchIndex {
    records: Arc<RwLock<Vec<EvidenceRecord>>>,
}

impl LocalSearchIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a record by `evidence_id`.
    pub fn upsert(&self, record: EvidenceRecord) {
        let mut records = self.records.write();
        if let Some(pos) = records
            .iter()
            .position(|r| r.evidence_id == record.evidence_id)
        {
            records[pos] = record;
        } else {
            records.push(record);
        }
    }

    /// Remove a record by `evidence_id`. Returns true if removed.
    pub fn remove(&self, evidence_id: &str) -> bool {
        let mut records = self.records.write();
        let before = records.len();
        records.retain(|r| r.evidence_id != evidence_id);
        records.len() < before
    }

    /// Search records by query. Returns up to `limit` results ranked by
    /// relevance: title matches first, then body matches.
    pub fn search(&self, query: &str, limit: usize) -> Vec<EvidenceRecord> {
        let query_lower = query.to_lowercase();
        let records = self.records.read();
        let mut title_matches = Vec::new();
        let mut body_matches = Vec::new();

        for record in records.iter() {
            let title_hit = record
                .title
                .as_ref()
                .map(|t| t.to_lowercase().contains(&query_lower))
                .unwrap_or(false);
            let body_hit = record
                .markdown
                .as_ref()
                .map(|m| m.to_lowercase().contains(&query_lower))
                .unwrap_or(false);

            if title_hit {
                title_matches.push(record.clone());
            } else if body_hit {
                body_matches.push(record.clone());
            }
        }

        title_matches.extend(body_matches);
        title_matches.truncate(limit);
        title_matches
    }

    /// Number of indexed records.
    pub fn len(&self) -> usize {
        self.records.read().len()
    }

    /// True if the index is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use url::Url;
    use webgate_core::WebGateError;

    struct FakeConnector {
        id: String,
        enabled: bool,
    }

    #[async_trait]
    impl SourceConnector for FakeConnector {
        fn descriptor(&self) -> ConnectorDescriptor {
            ConnectorDescriptor {
                id: self.id.clone(),
                display_name: self.id.clone(),
                enabled: self.enabled,
                supports_search: true,
                supports_fetch: true,
                supports_crawl: false,
            }
        }

        async fn search(
            &self,
            _request: SearchRequest,
        ) -> Result<Vec<EvidenceRecord>, WebGateError> {
            Ok(vec![])
        }

        async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
            Ok(EvidenceRecord {
                evidence_id: "ev-1".to_string(),
                connector_id: self.id.clone(),
                source_id: None,
                canonical_url: url,
                title: Some("fetched".to_string()),
                author: None,
                published_at: None,
                retrieved_at: "2026-01-01T00:00:00Z".to_string(),
                content_type: Some("text/html".to_string()),
                markdown: Some("# fetched".to_string()),
                content_hash: Some("abc".to_string()),
                metadata: serde_json::json!({}),
            })
        }
    }

    #[test]
    fn registry_registers_enabled_only() {
        let registry = ConnectorRegistry::new();
        registry.register(Arc::new(FakeConnector {
            id: "enabled".to_string(),
            enabled: true,
        }));
        registry.register(Arc::new(FakeConnector {
            id: "disabled".to_string(),
            enabled: false,
        }));
        assert!(registry.get("enabled").is_some());
        assert!(registry.get("disabled").is_none());
        assert_eq!(registry.list().len(), 1);
    }

    #[test]
    fn local_search_index_upsert_and_search() {
        let index = LocalSearchIndex::new();
        let url = Url::parse("https://example.com/1").unwrap();
        index.upsert(EvidenceRecord {
            evidence_id: "ev-1".to_string(),
            connector_id: "test".to_string(),
            source_id: None,
            canonical_url: url.clone(),
            title: Some("Rust Programming".to_string()),
            author: None,
            published_at: None,
            retrieved_at: "2026-01-01T00:00:00Z".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("# Rust\nRust is a systems language.".to_string()),
            content_hash: Some("abc".to_string()),
            metadata: serde_json::json!({}),
        });
        index.upsert(EvidenceRecord {
            evidence_id: "ev-2".to_string(),
            connector_id: "test".to_string(),
            source_id: None,
            canonical_url: url,
            title: Some("Python Guide".to_string()),
            author: None,
            published_at: None,
            retrieved_at: "2026-01-01T00:00:00Z".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("# Python\nPython is a scripting language.".to_string()),
            content_hash: Some("def".to_string()),
            metadata: serde_json::json!({}),
        });
        assert_eq!(index.len(), 2);
        let results = index.search("rust", 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].evidence_id, "ev-1");
    }

    #[test]
    fn local_search_index_title_ranked_first() {
        let index = LocalSearchIndex::new();
        let url = Url::parse("https://example.com/1").unwrap();
        index.upsert(EvidenceRecord {
            evidence_id: "ev-1".to_string(),
            connector_id: "test".to_string(),
            source_id: None,
            canonical_url: url.clone(),
            title: Some("Body only".to_string()),
            author: None,
            published_at: None,
            retrieved_at: "2026-01-01T00:00:00Z".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("Rust in body".to_string()),
            content_hash: Some("abc".to_string()),
            metadata: serde_json::json!({}),
        });
        index.upsert(EvidenceRecord {
            evidence_id: "ev-2".to_string(),
            connector_id: "test".to_string(),
            source_id: None,
            canonical_url: url,
            title: Some("Rust in title".to_string()),
            author: None,
            published_at: None,
            retrieved_at: "2026-01-01T00:00:00Z".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("Body text".to_string()),
            content_hash: Some("def".to_string()),
            metadata: serde_json::json!({}),
        });
        let results = index.search("rust", 10);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].evidence_id, "ev-2"); // title match first
        assert_eq!(results[1].evidence_id, "ev-1"); // body match second
    }

    #[test]
    fn local_search_index_remove() {
        let index = LocalSearchIndex::new();
        let url = Url::parse("https://example.com/1").unwrap();
        index.upsert(EvidenceRecord {
            evidence_id: "ev-1".to_string(),
            connector_id: "test".to_string(),
            source_id: None,
            canonical_url: url,
            title: Some("Test".to_string()),
            author: None,
            published_at: None,
            retrieved_at: "2026-01-01T00:00:00Z".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("Body".to_string()),
            content_hash: Some("abc".to_string()),
            metadata: serde_json::json!({}),
        });
        assert_eq!(index.len(), 1);
        assert!(index.remove("ev-1"));
        assert!(index.is_empty());
        assert!(!index.remove("ev-1"));
    }
}
