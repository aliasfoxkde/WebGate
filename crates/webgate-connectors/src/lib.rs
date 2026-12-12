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
}

use reqwest::{Client, RequestBuilder};
use std::time::Duration;

/// Configuration for the Crawl4AI sidecar adapter.
#[derive(Clone, Debug)]
pub struct Crawl4AIConfig {
    pub endpoint: Option<String>,
    pub bearer_token: Option<String>,
    pub timeout: Duration,
    pub max_response_bytes: usize,
}

impl Default for Crawl4AIConfig {
    fn default() -> Self {
        Self {
            endpoint: None,
            bearer_token: None,
            timeout: Duration::from_secs(120),
            max_response_bytes: 100 * 1024 * 1024, // 100 MB
        }
    }
}

/// Crawl4AI sidecar adapter for deep crawling and extraction.
pub struct Crawl4AIAdapter {
    config: Crawl4AIConfig,
    client: Option<Client>,
}

impl Crawl4AIAdapter {
    pub fn new(config: Crawl4AIConfig) -> Self {
        let client = if let Some(_endpoint) = &config.endpoint {
            Some(
                Client::builder()
                    .timeout(config.timeout)
                    .build()
                    .expect("failed to build HTTP client"),
            )
        } else {
            None
        };

        Self { config, client }
    }

    fn is_configured(&self) -> bool {
        self.config.endpoint.is_some()
    }

    fn build_request(&self, url: &str) -> Result<RequestBuilder, WebGateError> {
        let client = self.client.as_ref().ok_or_else(|| {
            WebGateError::BackendNotConfigured("crawl4ai endpoint not configured".to_string())
        })?;

        let mut request = client.get(url);
        if let Some(token) = &self.config.bearer_token {
            request = request.bearer_auth(token);
        }

        Ok(request)
    }

    /// Scrape a URL and return markdown content.
    pub async fn scrape(&self, url: &str) -> Result<String, WebGateError> {
        if !self.is_configured() {
            return Err(WebGateError::BackendNotConfigured(
                "crawl4ai not configured".to_string(),
            ));
        }

        let endpoint = self.config.endpoint.as_ref().unwrap();
        let scrape_url = format!("{}/scrape", endpoint);

        let request = self.build_request(&scrape_url)?.json(&serde_json::json!({
            "url": url,
            "formats": ["markdown"]
        }));

        let response = request
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("crawl4ai request failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "crawl4ai returned status {status}"
            )));
        }

        let bytes = response
            .bytes()
            .await
            .map_err(|e| WebGateError::Upstream(format!("failed to read response: {e}")))?;

        if bytes.len() > self.config.max_response_bytes {
            return Err(WebGateError::Upstream(format!(
                "response exceeded {} bytes",
                self.config.max_response_bytes
            )));
        }

        let json: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|e| WebGateError::Upstream(format!("invalid JSON: {e}")))?;

        let markdown = json["markdown"]
            .as_str()
            .ok_or_else(|| WebGateError::Upstream("missing markdown field".to_string()))?;

        Ok(markdown.to_string())
    }
}

#[async_trait]
impl SourceConnector for Crawl4AIAdapter {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "crawl4ai".to_string(),
            display_name: "Crawl4AI".to_string(),
            enabled: self.is_configured(),
            supports_search: false,
            supports_fetch: self.is_configured(),
            supports_crawl: self.is_configured(),
        }
    }

    async fn search(&self, _request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError> {
        Err(WebGateError::UnsupportedCapability(
            "crawl4ai does not support search".to_string(),
        ))
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        if !self.is_configured() {
            return Err(WebGateError::BackendNotConfigured(
                "crawl4ai not configured".to_string(),
            ));
        }

        let markdown = self.scrape(url.as_str()).await?;

        Ok(EvidenceRecord {
            evidence_id: uuid::Uuid::new_v4().to_string(),
            connector_id: "crawl4ai".to_string(),
            source_id: None,
            canonical_url: url,
            title: None,
            author: None,
            published_at: None,
            retrieved_at: chrono::Utc::now().to_rfc3339(),
            content_type: Some("text/markdown".to_string()),
            markdown: Some(markdown),
            content_hash: None,
            metadata: serde_json::json!({}),
        })
    }
}

#[cfg(test)]
mod crawl4ai_tests {
    use super::*;

    #[test]
    fn crawl4ai_disabled_when_not_configured() {
        let config = Crawl4AIConfig::default();
        let adapter = Crawl4AIAdapter::new(config);
        let descriptor = adapter.descriptor();
        assert!(!descriptor.enabled);
        assert!(!descriptor.supports_fetch);
        assert!(!descriptor.supports_crawl);
    }

    #[test]
    fn crawl4ai_descriptor_when_configured() {
        let config = Crawl4AIConfig {
            endpoint: Some("http://localhost:11235".to_string()),
            bearer_token: None,
            timeout: Duration::from_secs(30),
            max_response_bytes: 1024 * 1024,
        };
        let adapter = Crawl4AIAdapter::new(config);
        let descriptor = adapter.descriptor();
        assert!(descriptor.enabled);
        assert!(descriptor.supports_fetch);
        assert!(descriptor.supports_crawl);
    }

    #[tokio::test]
    async fn crawl4ai_fetch_fails_when_not_configured() {
        let config = Crawl4AIConfig::default();
        let adapter = Crawl4AIAdapter::new(config);
        let url = Url::parse("https://example.com").unwrap();
        let result = adapter.fetch(url).await;
        assert!(matches!(result, Err(WebGateError::BackendNotConfigured(_))));
    }
}

/// GitHub connector for repository and issue search.
pub struct GitHubConnector {
    client: reqwest::Client,
    token: Option<String>,
}

impl GitHubConnector {
    pub fn new(token: Option<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            token,
        }
    }

    fn build_request(&self, url: &str) -> reqwest::RequestBuilder {
        let mut request = self.client.get(url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        request
    }
}

#[async_trait]
impl SourceConnector for GitHubConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "github".to_string(),
            display_name: "GitHub".to_string(),
            enabled: true,
            supports_search: true,
            supports_fetch: true,
            supports_crawl: false,
        }
    }

    async fn search(&self, request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError> {
        let search_url = format!(
            "https://api.github.com/search/repositories?q={}&per_page={}",
            request.query,
            request.limit.unwrap_or(10)
        );

        let response = self
            .build_request(&search_url)
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("github search failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "github returned status {status}"
            )));
        }

        let json: serde_json::Value = response
            .json()
            .await
            .map_err(|e| WebGateError::Upstream(format!("invalid github response: {e}")))?;

        let mut records = Vec::new();
        if let Some(items) = json["items"].as_array() {
            for item in items {
                let url = Url::parse(item["html_url"].as_str().unwrap_or("")).map_err(|e| {
                    WebGateError::InvalidRequest(format!("invalid github url: {e}"))
                })?;

                records.push(EvidenceRecord {
                    evidence_id: uuid::Uuid::new_v4().to_string(),
                    connector_id: "github".to_string(),
                    source_id: item["id"].as_i64().map(|id| id.to_string()),
                    canonical_url: url,
                    title: item["full_name"].as_str().map(|s| s.to_string()),
                    author: item["owner"]["login"].as_str().map(|s| s.to_string()),
                    published_at: item["created_at"].as_str().map(|s| s.to_string()),
                    retrieved_at: chrono::Utc::now().to_rfc3339(),
                    content_type: Some("application/json".to_string()),
                    markdown: None,
                    content_hash: None,
                    metadata: item.clone(),
                });
            }
        }

        Ok(records)
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        // For GitHub, we can fetch repository metadata
        let api_url = format!("https://api.github.com/repos{}", url.path());

        let response = self
            .build_request(&api_url)
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("github fetch failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "github returned status {status}"
            )));
        }

        let json: serde_json::Value = response
            .json()
            .await
            .map_err(|e| WebGateError::Upstream(format!("invalid github response: {e}")))?;

        Ok(EvidenceRecord {
            evidence_id: uuid::Uuid::new_v4().to_string(),
            connector_id: "github".to_string(),
            source_id: json["id"].as_i64().map(|id| id.to_string()),
            canonical_url: url,
            title: json["full_name"].as_str().map(|s| s.to_string()),
            author: json["owner"]["login"].as_str().map(|s| s.to_string()),
            published_at: json["created_at"].as_str().map(|s| s.to_string()),
            retrieved_at: chrono::Utc::now().to_rfc3339(),
            content_type: Some("application/json".to_string()),
            markdown: None,
            content_hash: None,
            metadata: json,
        })
    }
}

/// RSS connector for fetching and parsing RSS/Atom feeds.
pub struct RSSConnector {
    client: reqwest::Client,
}

impl RSSConnector {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }
}

impl Default for RSSConnector {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl SourceConnector for RSSConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "rss".to_string(),
            display_name: "RSS".to_string(),
            enabled: true,
            supports_search: false,
            supports_fetch: true,
            supports_crawl: false,
        }
    }

    async fn search(&self, _request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError> {
        Err(WebGateError::UnsupportedCapability(
            "rss does not support search".to_string(),
        ))
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        let response = self
            .client
            .get(url.as_str())
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("rss fetch failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "rss returned status {status}"
            )));
        }

        let content = response
            .text()
            .await
            .map_err(|e| WebGateError::Upstream(format!("failed to read rss content: {e}")))?;

        // Simple RSS parsing - extract title and description
        // In a production implementation, this would use a proper RSS parser
        let title = content.find("<title>").and_then(|start| {
            content[start..]
                .find("</title>")
                .map(|end| content[start + 7..start + end].to_string())
        });

        let description = content.find("<description>").and_then(|start| {
            content[start..]
                .find("</description>")
                .map(|end| content[start + 13..start + end].to_string())
        });

        Ok(EvidenceRecord {
            evidence_id: uuid::Uuid::new_v4().to_string(),
            connector_id: "rss".to_string(),
            source_id: None,
            canonical_url: url,
            title,
            author: None,
            published_at: None,
            retrieved_at: chrono::Utc::now().to_rfc3339(),
            content_type: Some("application/rss+xml".to_string()),
            markdown: description,
            content_hash: None,
            metadata: serde_json::json!({}),
        })
    }
}

#[cfg(test)]
mod connector_tests {
    use super::*;

    #[test]
    fn github_connector_descriptor() {
        let connector = GitHubConnector::new(None);
        let descriptor = connector.descriptor();
        assert_eq!(descriptor.id, "github");
        assert!(descriptor.enabled);
        assert!(descriptor.supports_search);
        assert!(descriptor.supports_fetch);
        assert!(!descriptor.supports_crawl);
    }

    #[test]
    fn rss_connector_descriptor() {
        let connector = RSSConnector::new();
        let descriptor = connector.descriptor();
        assert_eq!(descriptor.id, "rss");
        assert!(descriptor.enabled);
        assert!(!descriptor.supports_search);
        assert!(descriptor.supports_fetch);
        assert!(!descriptor.supports_crawl);
    }
}

/// Reddit connector for subreddit and post search.
pub struct RedditConnector {
    client: reqwest::Client,
    client_id: Option<String>,
    client_secret: Option<String>,
}

impl RedditConnector {
    pub fn new(client_id: Option<String>, client_secret: Option<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            client_id,
            client_secret,
        }
    }

    fn build_request(&self, url: &str) -> reqwest::RequestBuilder {
        let mut request = self.client.get(url);
        // Reddit API uses OAuth, but for public endpoints we can use basic auth
        if let (Some(id), Some(secret)) = (&self.client_id, &self.client_secret) {
            request = request.basic_auth(id, Some(secret));
        }
        request
    }
}

#[async_trait]
impl SourceConnector for RedditConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "reddit".to_string(),
            display_name: "Reddit".to_string(),
            enabled: true,
            supports_search: true,
            supports_fetch: true,
            supports_crawl: false,
        }
    }

    async fn search(&self, request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError> {
        let search_url = format!(
            "https://www.reddit.com/search.json?q={}&limit={}",
            request.query,
            request.limit.unwrap_or(10)
        );

        let response = self
            .build_request(&search_url)
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("reddit search failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "reddit returned status {status}"
            )));
        }

        let json: serde_json::Value = response
            .json()
            .await
            .map_err(|e| WebGateError::Upstream(format!("invalid reddit response: {e}")))?;

        let mut records = Vec::new();
        if let Some(children) = json["data"]["children"].as_array() {
            for child in children {
                let data = &child["data"];
                let url = Url::parse(data["url"].as_str().unwrap_or("")).map_err(|e| {
                    WebGateError::InvalidRequest(format!("invalid reddit url: {e}"))
                })?;

                records.push(EvidenceRecord {
                    evidence_id: uuid::Uuid::new_v4().to_string(),
                    connector_id: "reddit".to_string(),
                    source_id: data["id"].as_str().map(|s| s.to_string()),
                    canonical_url: url,
                    title: data["title"].as_str().map(|s| s.to_string()),
                    author: data["author"].as_str().map(|s| s.to_string()),
                    published_at: data["created_utc"].as_f64().map(|ts| {
                        chrono::DateTime::from_timestamp(ts as i64, 0)
                            .map(|dt| dt.to_rfc3339())
                            .unwrap_or_default()
                    }),
                    retrieved_at: chrono::Utc::now().to_rfc3339(),
                    content_type: Some("application/json".to_string()),
                    markdown: data["selftext"].as_str().map(|s| s.to_string()),
                    content_hash: None,
                    metadata: data.clone(),
                });
            }
        }

        Ok(records)
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        // For Reddit, we can fetch post details
        let api_url = format!("{}.json", url);

        let response = self
            .build_request(&api_url)
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("reddit fetch failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "reddit returned status {status}"
            )));
        }

        let json: serde_json::Value = response
            .json()
            .await
            .map_err(|e| WebGateError::Upstream(format!("invalid reddit response: {e}")))?;

        // Reddit returns an array, take the first post
        let post = json[0]["data"]["children"][0]["data"].clone();

        Ok(EvidenceRecord {
            evidence_id: uuid::Uuid::new_v4().to_string(),
            connector_id: "reddit".to_string(),
            source_id: post["id"].as_str().map(|s| s.to_string()),
            canonical_url: url,
            title: post["title"].as_str().map(|s| s.to_string()),
            author: post["author"].as_str().map(|s| s.to_string()),
            published_at: post["created_utc"].as_f64().map(|ts| {
                chrono::DateTime::from_timestamp(ts as i64, 0)
                    .map(|dt| dt.to_rfc3339())
                    .unwrap_or_default()
            }),
            retrieved_at: chrono::Utc::now().to_rfc3339(),
            content_type: Some("application/json".to_string()),
            markdown: post["selftext"].as_str().map(|s| s.to_string()),
            content_hash: None,
            metadata: post,
        })
    }
}

/// X (Twitter) connector for tweet search.
pub struct XConnector {
    client: reqwest::Client,
    bearer_token: Option<String>,
}

impl XConnector {
    pub fn new(bearer_token: Option<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            bearer_token,
        }
    }

    fn build_request(&self, url: &str) -> reqwest::RequestBuilder {
        let mut request = self.client.get(url);
        if let Some(token) = &self.bearer_token {
            request = request.bearer_auth(token);
        }
        request
    }
}

#[async_trait]
impl SourceConnector for XConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "x".to_string(),
            display_name: "X (Twitter)".to_string(),
            enabled: true,
            supports_search: true,
            supports_fetch: true,
            supports_crawl: false,
        }
    }

    async fn search(&self, request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError> {
        if self.bearer_token.is_none() {
            return Err(WebGateError::BackendNotConfigured(
                "x bearer token not configured".to_string(),
            ));
        }

        let search_url = format!(
            "https://api.twitter.com/2/tweets/search/recent?query={}&max_results={}",
            request.query,
            request.limit.unwrap_or(10)
        );

        let response = self
            .build_request(&search_url)
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("x search failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "x returned status {status}"
            )));
        }

        let json: serde_json::Value = response
            .json()
            .await
            .map_err(|e| WebGateError::Upstream(format!("invalid x response: {e}")))?;

        let mut records = Vec::new();
        if let Some(tweets) = json["data"].as_array() {
            for tweet in tweets {
                let tweet_id = tweet["id"].as_str().unwrap_or("");
                let url = Url::parse(&format!("https://twitter.com/i/status/{tweet_id}"))
                    .map_err(|e| WebGateError::InvalidRequest(format!("invalid x url: {e}")))?;

                records.push(EvidenceRecord {
                    evidence_id: uuid::Uuid::new_v4().to_string(),
                    connector_id: "x".to_string(),
                    source_id: tweet["id"].as_str().map(|s| s.to_string()),
                    canonical_url: url,
                    title: None,
                    author: tweet["author_id"].as_str().map(|s| s.to_string()),
                    published_at: tweet["created_at"].as_str().map(|s| s.to_string()),
                    retrieved_at: chrono::Utc::now().to_rfc3339(),
                    content_type: Some("application/json".to_string()),
                    markdown: tweet["text"].as_str().map(|s| s.to_string()),
                    content_hash: None,
                    metadata: tweet.clone(),
                });
            }
        }

        Ok(records)
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        if self.bearer_token.is_none() {
            return Err(WebGateError::BackendNotConfigured(
                "x bearer token not configured".to_string(),
            ));
        }

        // Extract tweet ID from URL
        let tweet_id = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .ok_or_else(|| WebGateError::InvalidRequest("invalid x url".to_string()))?;

        let api_url = format!("https://api.twitter.com/2/tweets/{tweet_id}");

        let response = self
            .build_request(&api_url)
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("x fetch failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(WebGateError::Upstream(format!(
                "x returned status {status}"
            )));
        }

        let json: serde_json::Value = response
            .json()
            .await
            .map_err(|e| WebGateError::Upstream(format!("invalid x response: {e}")))?;

        let tweet = &json["data"];

        Ok(EvidenceRecord {
            evidence_id: uuid::Uuid::new_v4().to_string(),
            connector_id: "x".to_string(),
            source_id: tweet["id"].as_str().map(|s| s.to_string()),
            canonical_url: url,
            title: None,
            author: tweet["author_id"].as_str().map(|s| s.to_string()),
            published_at: tweet["created_at"].as_str().map(|s| s.to_string()),
            retrieved_at: chrono::Utc::now().to_rfc3339(),
            content_type: Some("application/json".to_string()),
            markdown: tweet["text"].as_str().map(|s| s.to_string()),
            content_hash: None,
            metadata: tweet.clone(),
        })
    }
}

#[cfg(test)]
mod social_connector_tests {
    use super::*;

    #[test]
    fn reddit_connector_descriptor() {
        let connector = RedditConnector::new(None, None);
        let descriptor = connector.descriptor();
        assert_eq!(descriptor.id, "reddit");
        assert!(descriptor.enabled);
        assert!(descriptor.supports_search);
        assert!(descriptor.supports_fetch);
        assert!(!descriptor.supports_crawl);
    }

    #[test]
    fn x_connector_descriptor() {
        let connector = XConnector::new(None);
        let descriptor = connector.descriptor();
        assert_eq!(descriptor.id, "x");
        assert!(descriptor.enabled);
        assert!(descriptor.supports_search);
        assert!(descriptor.supports_fetch);
        assert!(!descriptor.supports_crawl);
    }

    #[tokio::test]
    async fn x_connector_search_fails_without_token() {
        let connector = XConnector::new(None);
        let request = SearchRequest {
            query: "test".to_string(),
            limit: Some(10),
            cursor: None,
        };
        let result = connector.search(request).await;
        assert!(matches!(result, Err(WebGateError::BackendNotConfigured(_))));
    }
}
