//! Minimal HTTP abstraction for connectors.
//!
//! Connectors depend on this trait rather than a concrete client so tests can
//! inject deterministic scripted responses. The production implementation uses
//! `reqwest`; tests use a fake.

use async_trait::async_trait;
use webgate_core::WebGateError;

/// Ordered request headers.
pub type Headers = Vec<(String, String)>;

/// A raw HTTP response.
#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

impl HttpResponse {
    pub fn ok(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            body: body.into(),
        }
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

#[async_trait]
pub trait HttpClient: Send + Sync {
    async fn get(&self, url: &str, headers: &Headers) -> Result<HttpResponse, WebGateError>;
    async fn post_json(
        &self,
        url: &str,
        headers: &Headers,
        body: &str,
    ) -> Result<HttpResponse, WebGateError>;
}

/// Production client backed by `reqwest`.
#[derive(Clone, Default)]
pub struct ReqwestClient {
    client: reqwest::Client,
}

impl ReqwestClient {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }
}

fn apply_headers(builder: reqwest::RequestBuilder, headers: &Headers) -> reqwest::RequestBuilder {
    let mut builder = builder;
    for (name, value) in headers {
        if let (Ok(n), Ok(v)) = (
            reqwest::header::HeaderName::from_bytes(name.as_bytes()),
            reqwest::header::HeaderValue::from_str(value),
        ) {
            builder = builder.header(n, v);
        }
    }
    builder
}

#[async_trait]
impl HttpClient for ReqwestClient {
    async fn get(&self, url: &str, headers: &Headers) -> Result<HttpResponse, WebGateError> {
        let builder = apply_headers(self.client.get(url), headers);
        let response = builder
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("GET {url} failed: {e}")))?;
        let status = response.status().as_u16();
        let body = response
            .text()
            .await
            .map_err(|e| WebGateError::Upstream(format!("GET {url} body failed: {e}")))?;
        Ok(HttpResponse { status, body })
    }

    async fn post_json(
        &self,
        url: &str,
        headers: &Headers,
        body: &str,
    ) -> Result<HttpResponse, WebGateError> {
        let builder = apply_headers(self.client.post(url), headers);
        let response = builder
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("POST {url} failed: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| WebGateError::Upstream(format!("POST {url} body failed: {e}")))?;
        Ok(HttpResponse { status, body: text })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn success_range_check() {
        assert!(HttpResponse::ok("x").is_success());
        assert!(
            !HttpResponse {
                status: 404,
                body: String::new()
            }
            .is_success()
        );
    }
}
