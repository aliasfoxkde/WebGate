//! X (Twitter) data connector.
//!
//! Read-oriented, using the authorized X API v2 with an operator-supplied
//! bearer token. The connector never bypasses authentication, rate limits, or
//! access controls; without a token it reports `BackendNotConfigured`.
//! Retrieved content is untrusted evidence.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use url::Url;
use webgate_core::WebGateError;

use crate::http::{Headers, HttpClient, HttpResponse};
use crate::{ConnectorDescriptor, EvidenceRecord, SearchRequest, SourceConnector};

/// Configuration for the X connector.
#[derive(Clone, Debug)]
pub struct XConfig {
    pub enabled: bool,
    pub api_base: String,
    /// OAuth 2.0 bearer token supplied by the operator.
    pub bearer_token: Option<String>,
}

impl Default for XConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_base: "https://api.x.com/2".to_string(),
            bearer_token: None,
        }
    }
}

pub struct XConnector {
    config: XConfig,
    http: Arc<dyn HttpClient>,
}

impl XConnector {
    pub fn new(config: XConfig, http: Arc<dyn HttpClient>) -> Self {
        Self { config, http }
    }

    fn headers(&self) -> Result<Headers, WebGateError> {
        match &self.config.bearer_token {
            Some(token) => Ok(vec![(
                "Authorization".to_string(),
                format!("Bearer {token}"),
            )]),
            None => Err(WebGateError::BackendNotConfigured(
                "X connector requires an operator-supplied bearer token".to_string(),
            )),
        }
    }

    async fn get_json(&self, url: &str) -> Result<Value, WebGateError> {
        let headers = self.headers()?;
        let response = self.http.get(url, &headers).await?;
        self.decode(response, url).await
    }

    async fn decode(&self, response: HttpResponse, url: &str) -> Result<Value, WebGateError> {
        if !response.is_success() {
            return Err(WebGateError::Upstream(format!(
                "X API {url} returned status {}",
                response.status
            )));
        }
        serde_json::from_str(&response.body)
            .map_err(|e| WebGateError::Upstream(format!("X API {url} returned invalid JSON: {e}")))
    }
}

#[async_trait]
impl SourceConnector for XConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "x".to_string(),
            display_name: "X".to_string(),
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
            "{}/tweets/search/recent?query={}&max_results={}",
            self.config.api_base, encoded, limit
        );
        let json = self.get_json(&url).await?;
        let tweets = json
            .pointer("/data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut records = Vec::new();
        for tweet in tweets.into_iter().take(limit as usize) {
            records.push(tweet_record(&tweet)?);
        }
        Ok(records)
    }

    async fn fetch(&self, url: Url) -> Result<EvidenceRecord, WebGateError> {
        // Extract the tweet id from an x.com / twitter.com status URL.
        let id = tweet_id_from_url(&url)?;
        let api_url = format!("{}/tweets/{}", self.config.api_base, id);
        let json = self.get_json(&api_url).await?;
        let tweet = json
            .get("data")
            .ok_or_else(|| WebGateError::Upstream(format!("X API {api_url} had no tweet")))?;
        tweet_record(tweet)
    }
}

fn tweet_record(tweet: &Value) -> Result<EvidenceRecord, WebGateError> {
    let id = tweet
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| WebGateError::InvalidRequest("X tweet missing id".to_string()))?;
    let text = tweet
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string);
    let canonical = Url::parse(&format!("https://x.com/i/status/{id}"))
        .map_err(|e| WebGateError::InvalidRequest(format!("invalid X status url: {e}")))?;
    Ok(EvidenceRecord {
        evidence_id: format!("x:tweet:{id}"),
        connector_id: "x".to_string(),
        source_id: Some(id.to_string()),
        canonical_url: canonical,
        title: None,
        author: tweet
            .pointer("/author_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        published_at: tweet
            .get("created_at")
            .and_then(Value::as_str)
            .map(str::to_string),
        retrieved_at: now_unix_secs(),
        content_type: Some("application/json".to_string()),
        markdown: text,
        content_hash: None,
        metadata: serde_json::json!({
            "conversation_id": tweet.get("conversation_id"),
            "metrics": tweet.get("public_metrics"),
        }),
    })
}

fn tweet_id_from_url(url: &Url) -> Result<String, WebGateError> {
    let path = url.path();
    let id = path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        .ok_or_else(|| {
            WebGateError::InvalidRequest(format!("could not extract tweet id from {}", url))
        })?;
    Ok(id.to_string())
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

    fn config(token: Option<&str>) -> XConfig {
        XConfig {
            enabled: true,
            api_base: "https://api.x.com/2".to_string(),
            bearer_token: token.map(str::to_string),
        }
    }

    #[tokio::test]
    async fn search_requires_bearer_token() {
        let http = Arc::new(FakeHttp::new(vec![]));
        let connector = XConnector::new(config(None), http);
        let err = connector
            .search(SearchRequest {
                query: "x".to_string(),
                limit: None,
                cursor: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, WebGateError::BackendNotConfigured(_)));
    }

    #[tokio::test]
    async fn search_parses_tweets() {
        let body = serde_json::json!({
            "data": [
                {
                    "id": "123",
                    "text": "Hello world",
                    "author_id": "456",
                    "created_at": "2024-01-01T00:00:00.000Z",
                    "public_metrics": {"retweet_count": 1}
                }
            ]
        });
        let http = Arc::new(FakeHttp::new(vec![HttpResponse::ok(body.to_string())]));
        let connector = XConnector::new(config(Some("token")), http.clone());
        let records = connector
            .search(SearchRequest {
                query: "hello".to_string(),
                limit: Some(5),
                cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].source_id.as_deref(), Some("123"));
        assert_eq!(records[0].markdown.as_deref(), Some("Hello world"));
        assert!(http.requests()[0].contains("tweets/search/recent"));
    }

    #[test]
    fn tweet_id_extraction() {
        let url = Url::parse("https://x.com/user/status/1234567890").unwrap();
        assert_eq!(tweet_id_from_url(&url).unwrap(), "1234567890");
        let bad = Url::parse("https://x.com/user").unwrap();
        assert!(tweet_id_from_url(&bad).is_err());
    }
}
