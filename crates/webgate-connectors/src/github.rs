//! GitHub data connector.
//!
//! Read-oriented, using the authorized GitHub REST API. An optional token
//! raises rate limits; the connector never bypasses authentication or quotas.
//! Retrieved content is untrusted evidence.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use url::Url;
use webgate_core::WebGateError;

use crate::http::{Headers, HttpClient, HttpResponse};
use crate::{ConnectorDescriptor, EvidenceRecord, SearchRequest, SourceConnector};

/// Configuration for the GitHub connector.
#[derive(Clone, Debug)]
pub struct GitHubConfig {
    pub enabled: bool,
    pub api_base: String,
    /// Optional personal access token for higher rate limits.
    pub token: Option<String>,
    pub user_agent: String,
}

impl Default for GitHubConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_base: "https://api.github.com".to_string(),
            token: None,
            user_agent: "WebGate".to_string(),
        }
    }
}

pub struct GitHubConnector {
    config: GitHubConfig,
    http: Arc<dyn HttpClient>,
}

impl GitHubConnector {
    pub fn new(config: GitHubConfig, http: Arc<dyn HttpClient>) -> Self {
        Self { config, http }
    }

    fn headers(&self) -> Headers {
        let mut headers = vec![
            (
                "Accept".to_string(),
                "application/vnd.github+json".to_string(),
            ),
            ("User-Agent".to_string(), self.config.user_agent.clone()),
            ("X-GitHub-Api-Version".to_string(), "2022-11-28".to_string()),
        ];
        if let Some(token) = &self.config.token {
            headers.push(("Authorization".to_string(), format!("Bearer {token}")));
        }
        headers
    }

    async fn get_json(&self, url: &str) -> Result<Value, WebGateError> {
        let response = self.http.get(url, &self.headers()).await?;
        self.decode(response, url).await
    }

    async fn decode(&self, response: HttpResponse, url: &str) -> Result<Value, WebGateError> {
        if !response.is_success() {
            return Err(WebGateError::Upstream(format!(
                "GitHub API {url} returned status {}",
                response.status
            )));
        }
        serde_json::from_str(&response.body).map_err(|e| {
            WebGateError::Upstream(format!("GitHub API {url} returned invalid JSON: {e}"))
        })
    }
}

#[async_trait]
impl SourceConnector for GitHubConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "github".to_string(),
            display_name: "GitHub".to_string(),
            enabled: self.config.enabled,
            supports_search: true,
            supports_fetch: true,
            supports_crawl: false,
        }
    }

    async fn search(&self, request: SearchRequest) -> Result<Vec<EvidenceRecord>, WebGateError> {
        let limit = request.limit.unwrap_or(10).clamp(1, 100);
        let encoded = urlencode(&request.query);
        let url = format!(
            "{}/search/repositories?q={}&per_page={}",
            self.config.api_base, encoded, limit
        );
        let json = self.get_json(&url).await?;
        let items = json
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut records = Vec::new();
        for item in items.into_iter().take(limit as usize) {
            records.push(repository_record(&item)?);
        }
        Ok(records)
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        let json = self.get_json(url.as_str()).await?;
        repository_record(&json)
    }
}

fn repository_record(item: &Value) -> Result<EvidenceRecord, WebGateError> {
    let full_name = item
        .get("full_name")
        .and_then(Value::as_str)
        .ok_or_else(|| WebGateError::InvalidRequest("GitHub item missing full_name".to_string()))?;
    let html_url = item
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("https://github.com/")
        .to_string();
    let canonical = Url::parse(&html_url)
        .map_err(|e| WebGateError::InvalidRequest(format!("invalid GitHub url {html_url}: {e}")))?;
    let owner = item
        .pointer("/owner/login")
        .and_then(Value::as_str)
        .map(str::to_string);
    let description = item
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(EvidenceRecord {
        evidence_id: format!("github:repository:{full_name}"),
        connector_id: "github".to_string(),
        source_id: Some(full_name.to_string()),
        canonical_url: canonical,
        title: Some(full_name.to_string()),
        author: owner,
        published_at: item
            .get("created_at")
            .and_then(Value::as_str)
            .map(str::to_string),
        retrieved_at: now_unix_secs(),
        content_type: Some("application/vnd.github.repository+json".to_string()),
        markdown: description,
        content_hash: None,
        metadata: serde_json::json!({
            "stars": item.get("stargazers_count"),
            "forks": item.get("forks_count"),
            "language": item.get("language"),
            "topics": item.get("topics"),
        }),
    })
}

fn urlencode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn now_unix_secs() -> String {
    // Deterministic-enough timestamp without pulling in a chrono dependency.
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| format!("{}", d.as_secs()))
        .unwrap_or_else(|_| "0".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpClient;
    use std::sync::Mutex;

    struct FakeHttp {
        responses: Mutex<Vec<HttpResponse>>,
        requests: Mutex<Vec<String>>,
    }

    impl FakeHttp {
        fn new(responses: Vec<HttpResponse>) -> Self {
            Self {
                responses: Mutex::new(responses),
                requests: Mutex::new(Vec::new()),
            }
        }
        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl HttpClient for FakeHttp {
        async fn get(&self, url: &str, _headers: &Headers) -> Result<HttpResponse, WebGateError> {
            self.requests.lock().unwrap().push(url.to_string());
            Ok(self.responses.lock().unwrap().remove(0))
        }
        async fn post_json(
            &self,
            _url: &str,
            _headers: &Headers,
            _body: &str,
        ) -> Result<HttpResponse, WebGateError> {
            unimplemented!()
        }
    }

    fn config() -> GitHubConfig {
        GitHubConfig {
            enabled: true,
            api_base: "https://api.github.com".to_string(),
            token: Some("test-token".to_string()),
            user_agent: "WebGate-test".to_string(),
        }
    }

    #[tokio::test]
    async fn search_parses_repositories() {
        let body = serde_json::json!({
            "items": [
                {
                    "full_name": "octocat/Hello-World",
                    "html_url": "https://github.com/octocat/Hello-World",
                    "description": "My first repository",
                    "owner": {"login": "octocat"},
                    "created_at": "2011-01-26T19:01:12Z",
                    "stargazers_count": 100,
                    "forks_count": 20,
                    "language": "Rust"
                }
            ]
        });
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok(body.to_string())]));
        let connector = GitHubConnector::new(config(), http.clone());
        let records = connector
            .search(SearchRequest {
                query: "rust webgate".to_string(),
                limit: Some(5),
                cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].source_id.as_deref(), Some("octocat/Hello-World"));
        assert_eq!(records[0].author.as_deref(), Some("octocat"));
        assert_eq!(
            records[0].canonical_url.as_str(),
            "https://github.com/octocat/Hello-World"
        );
        assert!(http.requests()[0].contains("q=rust+webgate"));
    }

    #[tokio::test]
    async fn search_surfaces_api_error_status() {
        let http = Arc::new(FakeHttp::new(vec![HttpResponse {
            status: 403,
            body: r#"{"message":"rate limit exceeded"}"#.to_string(),
        }]));
        let connector = GitHubConnector::new(config(), http);
        let err = connector
            .search(SearchRequest {
                query: "x".to_string(),
                limit: None,
                cursor: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
        assert!(err.to_string().contains("403"));
    }

    #[test]
    fn urlencode_escapes_reserved_characters() {
        assert_eq!(urlencode("a b&c=d"), "a+b%26c%3Dd");
    }
}
