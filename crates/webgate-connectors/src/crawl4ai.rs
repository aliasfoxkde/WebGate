//! Crawl4AI sidecar client.
//!
//! Crawl4AI is an optional, separately deployed self-hosted HTTP sidecar for
//! deep crawling and extraction. WebGate owns the contract; the sidecar is a
//! replaceable runtime and is never embedded in Cargo. This client is a
//! crawler runtime, distinct from the read-oriented [`SourceConnector`]s.
//!
//! [`SourceConnector`]: crate::SourceConnector

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use webgate_core::WebGateError;

use crate::http::{Headers, HttpClient};

/// Configuration for the Crawl4AI sidecar.
#[derive(Clone, Debug)]
pub struct Crawl4AiConfig {
    pub enabled: bool,
    /// Base URL of the self-hosted sidecar. Never expose it to untrusted networks.
    pub base_url: String,
    /// Optional bearer token for the sidecar.
    pub token: Option<String>,
    #[allow(dead_code)]
    pub timeout: Duration,
}

impl Default for Crawl4AiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: "http://127.0.0.1:11235".to_string(),
            token: None,
            timeout: Duration::from_secs(120),
        }
    }
}

/// Normalized crawl output.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CrawlOutput {
    pub url: String,
    pub markdown: Option<String>,
    pub success: bool,
}

pub struct Crawl4AiClient {
    config: Crawl4AiConfig,
    http: Arc<dyn HttpClient>,
}

impl Crawl4AiClient {
    pub fn new(config: Crawl4AiConfig, http: Arc<dyn HttpClient>) -> Self {
        Self { config, http }
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    fn headers(&self) -> Result<Headers, WebGateError> {
        if !self.config.enabled {
            return Err(WebGateError::BackendNotConfigured(
                "Crawl4AI sidecar is disabled".to_string(),
            ));
        }
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        if let Some(token) = &self.config.token {
            headers.push(("Authorization".to_string(), format!("Bearer {token}")));
        }
        Ok(headers)
    }

    /// Crawl a single URL and return its markdown content.
    pub async fn crawl(&self, url: &str) -> Result<CrawlOutput, WebGateError> {
        let headers = self.headers()?;
        let body = json!({ "urls": [url], "priority": 1 }).to_string();
        let endpoint = format!("{}/crawl", self.config.base_url.trim_end_matches('/'));
        let response = self.http.post_json(&endpoint, &headers, &body).await?;
        if !response.is_success() {
            return Err(WebGateError::Upstream(format!(
                "Crawl4AI {endpoint} returned status {}",
                response.status
            )));
        }
        let value: Value = serde_json::from_str(&response.body).map_err(|e| {
            WebGateError::Upstream(format!("Crawl4AI {endpoint} returned invalid JSON: {e}"))
        })?;
        Ok(parse_crawl_output(url, &value))
    }

    /// Run a structured extraction against a URL.
    pub async fn extract(&self, url: &str, goal: &str) -> Result<Value, WebGateError> {
        let headers = self.headers()?;
        let body = json!({ "urls": [url], "goal": goal }).to_string();
        let endpoint = format!("{}/extract", self.config.base_url.trim_end_matches('/'));
        let response = self.http.post_json(&endpoint, &headers, &body).await?;
        if !response.is_success() {
            return Err(WebGateError::Upstream(format!(
                "Crawl4AI {endpoint} returned status {}",
                response.status
            )));
        }
        serde_json::from_str(&response.body).map_err(|e| {
            WebGateError::Upstream(format!("Crawl4AI {endpoint} returned invalid JSON: {e}"))
        })
    }
}

fn parse_crawl_output(url: &str, value: &Value) -> CrawlOutput {
    // Crawl4AI results may be a top-level list or under "results".
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| value.as_array().cloned().unwrap_or_default());
    let first = results.first();
    let markdown = first
        .and_then(|r| r.get("markdown").or_else(|| r.get("cleaned_markdown")))
        .and_then(Value::as_str)
        .map(str::to_string);
    let success = first
        .and_then(|r| r.get("success"))
        .and_then(Value::as_bool)
        .unwrap_or(markdown.is_some());
    CrawlOutput {
        url: url.to_string(),
        markdown,
        success,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpResponse;
    use std::sync::Mutex;

    struct FakeHttp {
        responses: Mutex<Vec<HttpResponse>>,
        requests: Mutex<Vec<(String, String)>>,
        headers: Mutex<Vec<Headers>>,
    }

    impl FakeHttp {
        fn new(responses: Vec<HttpResponse>) -> Self {
            Self {
                responses: Mutex::new(responses),
                requests: Mutex::new(Vec::new()),
                headers: Mutex::new(Vec::new()),
            }
        }
        fn requests(&self) -> Vec<(String, String)> {
            self.requests.lock().unwrap().clone()
        }
        fn recorded_headers(&self) -> Vec<Headers> {
            self.headers.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl HttpClient for FakeHttp {
        async fn get(&self, _url: &str, _headers: &Headers) -> Result<HttpResponse, WebGateError> {
            unimplemented!()
        }
        async fn post_json(
            &self,
            url: &str,
            headers: &Headers,
            body: &str,
        ) -> Result<HttpResponse, WebGateError> {
            self.requests
                .lock()
                .unwrap()
                .push((url.to_string(), body.to_string()));
            self.headers.lock().unwrap().push(headers.clone());
            Ok(self.responses.lock().unwrap().remove(0))
        }
    }

    fn config(enabled: bool) -> Crawl4AiConfig {
        Crawl4AiConfig {
            enabled,
            base_url: "http://127.0.0.1:11235".to_string(),
            token: Some("sidecar-token".to_string()),
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn crawl_posts_to_sidecar_and_parses_markdown() {
        let body = serde_json::json!({
            "results": [
                { "url": "https://example.com", "markdown": "# Hello", "success": true }
            ]
        });
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok(body.to_string())]));
        let client = Crawl4AiClient::new(config(true), http.clone());
        let output = client.crawl("https://example.com").await.unwrap();
        assert!(output.success);
        assert_eq!(output.markdown.as_deref(), Some("# Hello"));
        let (url, body) = &http.requests()[0];
        assert_eq!(url, "http://127.0.0.1:11235/crawl");
        assert!(body.contains("https://example.com"));
    }

    #[tokio::test]
    async fn crawl_disabled_reports_not_configured() {
        let http = Arc::new(FakeHttp::new(vec![]));
        let client = Crawl4AiClient::new(config(false), http);
        let err = client.crawl("https://example.com").await.unwrap_err();
        assert!(matches!(err, WebGateError::BackendNotConfigured(_)));
    }

    #[tokio::test]
    async fn crawl_surfaces_sidecar_error_status() {
        let http = Arc::new(FakeHttp::new(vec![HttpResponse {
            status: 500,
            body: "internal error".to_string(),
        }]));
        let client = Crawl4AiClient::new(config(true), http);
        let err = client.crawl("https://example.com").await.unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
    }

    #[tokio::test]
    async fn extract_posts_goal() {
        let body = serde_json::json!({ "extracted": { "title": "X" } });
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok(body.to_string())]));
        let client = Crawl4AiClient::new(config(true), http.clone());
        let value = client
            .extract("https://example.com", "title")
            .await
            .unwrap();
        assert_eq!(value["extracted"]["title"], "X");
        assert!(http.requests()[0].0.ends_with("/extract"));
    }

    struct ErrorHttp;

    #[async_trait::async_trait]
    impl HttpClient for ErrorHttp {
        async fn get(&self, _url: &str, _headers: &Headers) -> Result<HttpResponse, WebGateError> {
            unimplemented!()
        }
        async fn post_json(
            &self,
            _url: &str,
            _headers: &Headers,
            _body: &str,
        ) -> Result<HttpResponse, WebGateError> {
            Err(WebGateError::Timeout("request timed out".to_string()))
        }
    }

    #[tokio::test]
    async fn auth_token_is_sent_as_bearer_header() {
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok("[]".to_string())]));
        let client = Crawl4AiClient::new(config(true), http.clone());
        client.crawl("https://example.com").await.unwrap();
        let headers = http.recorded_headers();
        assert!(headers[0].contains(&(
            "Authorization".to_string(),
            "Bearer sidecar-token".to_string()
        )));
    }

    #[tokio::test]
    async fn crawl_surfaces_rate_limit_status() {
        let http = Arc::new(FakeHttp::new(vec![HttpResponse {
            status: 429,
            body: "too many requests".to_string(),
        }]));
        let client = Crawl4AiClient::new(config(true), http);
        let err = client.crawl("https://example.com").await.unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
    }

    #[tokio::test]
    async fn crawl_propagates_transport_timeout() {
        let client = Crawl4AiClient::new(config(true), Arc::new(ErrorHttp));
        let err = client.crawl("https://example.com").await.unwrap_err();
        assert!(matches!(err, WebGateError::Timeout(_)));
    }

    #[tokio::test]
    async fn crawl_reports_malformed_json() {
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok(
            "not json".to_string(),
        )]));
        let client = Crawl4AiClient::new(config(true), http);
        let err = client.crawl("https://example.com").await.unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
    }
}
