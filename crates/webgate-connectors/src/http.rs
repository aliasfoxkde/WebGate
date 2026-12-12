//! Minimal HTTP abstraction for connectors.
//!
//! Connectors depend on this trait rather than a concrete client so tests can
//! inject deterministic scripted responses. The production implementation uses
//! `reqwest`; tests use a fake.

use async_trait::async_trait;
use webgate_core::WebGateError;
use webgate_core::policy::{EgressPolicy, SystemDnsResolver, validate_egress_url};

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

/// Upper bound on a connector response body. A connector that needs more
/// must stream it deliberately rather than buffer an unbounded body.
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
/// Redirect hops followed before giving up.
const MAX_REDIRECTS: usize = 5;

/// Production client backed by `reqwest`.
///
/// Redirects are followed manually so every hop is re-validated by the egress
/// policy: reqwest's automatic policy would only check the first URL and a
/// public URL could redirect to a metadata or loopback address.
#[derive(Clone)]
pub struct ReqwestClient {
    client: reqwest::Client,
    egress: EgressPolicy,
}

impl Default for ReqwestClient {
    fn default() -> Self {
        Self::new(EgressPolicy::default())
    }
}

impl ReqwestClient {
    pub fn new(egress: EgressPolicy) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        Self { client, egress }
    }

    /// Send one request, re-validating every redirect target and bounding the
    /// response body. Only GET redirects are followed; a redirected POST is
    /// returned to the caller, which owns its retry semantics.
    async fn send_validated(
        &self,
        method: reqwest::Method,
        url: &str,
        headers: &Headers,
        body: Option<&str>,
    ) -> Result<HttpResponse, WebGateError> {
        let mut current = reqwest::Url::parse(url)
            .map_err(|e| WebGateError::InvalidRequest(format!("invalid url {url}: {e}")))?;
        for _ in 0..=MAX_REDIRECTS {
            validate_egress_url(current.as_str(), &self.egress, &SystemDnsResolver)?;
            let mut builder = self.client.request(method.clone(), current.clone());
            builder = apply_headers(builder, headers);
            if let Some(body) = body {
                builder = builder.body(body.to_string());
            }
            let response = builder
                .send()
                .await
                .map_err(|e| WebGateError::Upstream(format!("{method} {current} failed: {e}")))?;
            let status = response.status();
            if method == reqwest::Method::GET && status.is_redirection() {
                if let Some(location) = response.headers().get(reqwest::header::LOCATION) {
                    let location = location.to_str().map_err(|e| {
                        WebGateError::Upstream(format!("invalid redirect location: {e}"))
                    })?;
                    current = current.join(location).map_err(|e| {
                        WebGateError::Upstream(format!("invalid redirect target {location}: {e}"))
                    })?;
                    continue;
                }
            }
            let body = read_bounded(response).await?;
            return Ok(HttpResponse {
                status: status.as_u16(),
                body,
            });
        }
        Err(WebGateError::Upstream(format!(
            "too many redirects for {url}"
        )))
    }
}

/// Read a response body with a hard size cap, rejecting early when the
/// declared length already exceeds it.
async fn read_bounded(mut response: reqwest::Response) -> Result<String, WebGateError> {
    if let Some(length) = response.content_length() {
        if length > MAX_RESPONSE_BYTES as u64 {
            return Err(WebGateError::Upstream(format!(
                "response body of {length} bytes exceeds the {MAX_RESPONSE_BYTES} byte cap"
            )));
        }
    }
    let mut collected: Vec<u8> = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| WebGateError::Upstream(format!("reading response body failed: {e}")))?
    {
        if collected.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(WebGateError::Upstream(format!(
                "response body exceeds the {MAX_RESPONSE_BYTES} byte cap"
            )));
        }
        collected.extend_from_slice(&chunk);
    }
    String::from_utf8(collected)
        .map_err(|e| WebGateError::Upstream(format!("response body is not UTF-8: {e}")))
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
        self.send_validated(reqwest::Method::GET, url, headers, None)
            .await
    }

    async fn post_json(
        &self,
        url: &str,
        headers: &Headers,
        body: &str,
    ) -> Result<HttpResponse, WebGateError> {
        self.send_validated(reqwest::Method::POST, url, headers, Some(body))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn private_target_is_rejected_before_network() {
        let client = ReqwestClient::default();
        let error = client
            .get("http://127.0.0.1:9/admin", &Headers::new())
            .await
            .expect_err("loopback must be rejected by the default egress policy");
        assert!(matches!(error, WebGateError::PolicyDenied(_)));
    }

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
