//! Reddit data connector.
//!
//! Read-oriented, using Reddit's public JSON endpoints with a descriptive
//! user agent. The connector never bypasses authentication, rate limits, or
//! access controls. Retrieved content is untrusted evidence.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use url::Url;
use webgate_core::WebGateError;

use crate::http::{Headers, HttpClient, HttpResponse};
use crate::{ConnectorDescriptor, EvidenceRecord, SearchRequest, SourceConnector};

/// Configuration for the Reddit connector.
#[derive(Clone, Debug)]
pub struct RedditConfig {
    pub enabled: bool,
    pub api_base: String,
    pub user_agent: String,
}

impl Default for RedditConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_base: "https://www.reddit.com".to_string(),
            user_agent: "WebGate:0.1.0 (research connector)".to_string(),
        }
    }
}

pub struct RedditConnector {
    config: RedditConfig,
    http: Arc<dyn HttpClient>,
}

impl RedditConnector {
    pub fn new(config: RedditConfig, http: Arc<dyn HttpClient>) -> Self {
        Self { config, http }
    }

    fn headers(&self) -> Headers {
        vec![("User-Agent".to_string(), self.config.user_agent.clone())]
    }

    async fn get_json(&self, url: &str) -> Result<Value, WebGateError> {
        let response = self.http.get(url, &self.headers()).await?;
        self.decode(response, url).await
    }

    async fn decode(&self, response: HttpResponse, url: &str) -> Result<Value, WebGateError> {
        if !response.is_success() {
            return Err(WebGateError::Upstream(format!(
                "Reddit API {url} returned status {}",
                response.status
            )));
        }
        serde_json::from_str(&response.body).map_err(|e| {
            WebGateError::Upstream(format!("Reddit API {url} returned invalid JSON: {e}"))
        })
    }
}

#[async_trait]
impl SourceConnector for RedditConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "reddit".to_string(),
            display_name: "Reddit".to_string(),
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
            "{}/search.json?q={}&limit={}&raw_json=1",
            self.config.api_base, encoded, limit
        );
        let json = self.get_json(&url).await?;
        let children = json
            .pointer("/data/children")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut records = Vec::new();
        for child in children.into_iter().take(limit as usize) {
            if let Some(post) = child.get("data") {
                records.push(post_record(post)?);
            }
        }
        Ok(records)
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        // Reddit exposes JSON by appending .json to a thread URL.
        let json_url = ensure_json(&url)?;
        let json = self.get_json(json_url.as_str()).await?;
        // A thread response is a list: [listing, listing]; the post is the first
        // element of the first listing's children.
        let post = json
            .get(0)
            .and_then(|v| v.pointer("/data/children/0/data"))
            .ok_or_else(|| WebGateError::Upstream(format!("Reddit thread {url} had no post")))?;
        post_record(post)
    }
}

fn post_record(post: &Value) -> Result<EvidenceRecord, WebGateError> {
    let id = post
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| WebGateError::InvalidRequest("Reddit post missing id".to_string()))?;
    let permalink = post.get("permalink").and_then(Value::as_str).unwrap_or("/");
    let canonical = Url::parse(&format!("https://www.reddit.com{permalink}")).map_err(|e| {
        WebGateError::InvalidRequest(format!("invalid Reddit permalink {permalink}: {e}"))
    })?;
    let title = post
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string);
    let selftext = post
        .get("selftext")
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(EvidenceRecord {
        evidence_id: format!("reddit:post:{id}"),
        connector_id: "reddit".to_string(),
        source_id: Some(id.to_string()),
        canonical_url: canonical,
        title,
        author: post
            .get("author")
            .and_then(Value::as_str)
            .map(str::to_string),
        published_at: post
            .get("created_utc")
            .and_then(Value::as_f64)
            .map(|secs| format!("{}", secs as u64)),
        retrieved_at: now_unix_secs(),
        content_type: Some("application/json".to_string()),
        markdown: selftext,
        content_hash: None,
        metadata: serde_json::json!({
            "subreddit": post.get("subreddit"),
            "score": post.get("score"),
            "num_comments": post.get("num_comments"),
            "url": post.get("url"),
        }),
    })
}

fn ensure_json(url: &Url) -> Result<Url, WebGateError> {
    let mut s = url.as_str().to_string();
    if !s.contains(".json") {
        if s.ends_with('/') {
            s.push_str(".json");
        } else {
            s.push_str("/.json");
        }
    }
    Url::parse(&s).map_err(|e| WebGateError::InvalidRequest(format!("invalid Reddit url: {e}")))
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
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| format!("{}", d.as_secs()))
        .unwrap_or_else(|_| "0".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpResponse;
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

    fn config() -> RedditConfig {
        RedditConfig {
            enabled: true,
            api_base: "https://www.reddit.com".to_string(),
            user_agent: "WebGate-test".to_string(),
        }
    }

    #[tokio::test]
    async fn search_parses_posts() {
        let body = serde_json::json!({
            "data": {
                "children": [
                    {
                        "data": {
                            "id": "abc123",
                            "title": "Rust in production",
                            "permalink": "/r/rust/comments/abc123/rust_in_production/",
                            "author": "rustacean",
                            "created_utc": 1704067200.0,
                            "selftext": "We shipped it.",
                            "subreddit": "rust",
                            "score": 42,
                            "num_comments": 7,
                            "url": "https://example.com"
                        }
                    }
                ]
            }
        });
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok(body.to_string())]));
        let connector = RedditConnector::new(config(), http.clone());
        let records = connector
            .search(SearchRequest {
                query: "rust".to_string(),
                limit: Some(5),
                cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].source_id.as_deref(), Some("abc123"));
        assert_eq!(records[0].author.as_deref(), Some("rustacean"));
        assert!(http.requests()[0].contains("q=rust"));
        assert!(http.requests()[0].contains("search.json"));
    }

    #[tokio::test]
    async fn fetch_appends_json_and_parses_thread() {
        let body = serde_json::json!([
            { "data": { "children": [ { "data": {
                "id": "thread1",
                "title": "Thread title",
                "permalink": "/r/test/comments/thread1/x/",
                "author": "op",
                "selftext": "body"
            } } ] } }
        ]);
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok(body.to_string())]));
        let connector = RedditConnector::new(config(), http.clone());
        let record = connector
            .fetch(Url::parse("https://www.reddit.com/r/test/comments/thread1/x/").unwrap())
            .await
            .unwrap();
        assert_eq!(record.source_id.as_deref(), Some("thread1"));
        assert!(http.requests()[0].ends_with("/.json"));
    }

    #[test]
    fn ensure_json_appends_suffix() {
        let u =
            ensure_json(&Url::parse("https://www.reddit.com/r/x/comments/1/").unwrap()).unwrap();
        assert!(u.as_str().ends_with(".json"));
    }
}
