//! HTTP facade. Business logic belongs in webgate-runtime, not route handlers.
//!
//! Every route except `/health` is guarded by an optional bearer token. URL
//! fetching is validated against the egress (SSRF) policy before any request
//! leaves the process. Retrieved evidence is returned as untrusted data.

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use webgate_core::policy::{EgressPolicy, SystemDnsResolver, validate_egress_url};
use webgate_core::{
    ChatCompletionChunk, ChatCompletionRequest, ModelListResponse, ModelObject, OpenAiError,
    OpenAiErrorEnvelope, WebGateError,
};
use webgate_runtime::WebGateRuntime;

/// Configuration for the HTTP facade.
#[derive(Clone, Default)]
pub struct ApiConfig {
    /// Optional bearer token. When set, every route except `/health` requires
    /// `Authorization: Bearer <token>`. When `None`, auth is disabled, which is
    /// only appropriate for a loopback bind.
    pub auth_token: Option<String>,
    /// Egress policy applied to URL-fetching endpoints.
    pub egress: EgressPolicy,
}

#[derive(Clone)]
struct ApiState {
    runtime: WebGateRuntime,
    config: ApiConfig,
}

/// Build the HTTP router over the shared runtime.
pub fn router(runtime: WebGateRuntime, config: ApiConfig) -> Router {
    let state = ApiState { runtime, config };
    Router::new()
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .route("/ready", get(readiness))
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/research", post(research))
        .route("/v1/fetch", post(fetch))
        .route("/v1/crawl", post(crawl))
        .with_state(state)
}

/// Request body for `/v1/research`.
#[derive(serde::Deserialize, serde::Serialize)]
pub struct ResearchRequest {
    pub connector: String,
    pub query: String,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Request body for `/v1/fetch`.
#[derive(serde::Deserialize, serde::Serialize)]
pub struct FetchRequest {
    pub connector: String,
    pub url: String,
}

/// Request body for `/v1/crawl`.
#[derive(serde::Deserialize, serde::Serialize)]
pub struct CrawlRequest {
    pub url: String,
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "service": "webgate",
        "phase": "scaffold"
    }))
}

async fn metrics(State(state): State<ApiState>) -> Json<serde_json::Value> {
    let providers = state.runtime.providers().list().len();
    let connectors = state.runtime.connectors().list().len();
    Json(serde_json::json!({
        "providers": providers,
        "connectors": connectors,
    }))
}

async fn readiness(State(state): State<ApiState>) -> Json<serde_json::Value> {
    let providers_ready = !state.runtime.providers().list().is_empty();
    let connectors_ready = !state.runtime.connectors().list().is_empty();
    Json(serde_json::json!({
        "ready": providers_ready || connectors_ready,
        "providers": providers_ready,
        "connectors": connectors_ready,
    }))
}

async fn models(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        return resp;
    }
    // List only registered, enabled providers. Never advertise imaginary model
    // IDs; the model specifier is the provider id (prefix before the first colon).
    let data = state
        .runtime
        .providers()
        .list()
        .into_iter()
        .filter(|d| d.enabled)
        .map(|d| ModelObject {
            id: d.id,
            object: "model".to_string(),
            created: now_unix_secs(),
            owned_by: d.display_name,
        })
        .collect();
    Json(ModelListResponse {
        object: "list".to_string(),
        data,
    })
    .into_response()
}

async fn chat_completions(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(request): Json<ChatCompletionRequest>,
) -> Response {
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        return resp;
    }
    let model = request.model.clone();
    tracing::debug!(model = %model, stream = request.stream, "chat completion request");
    if request.stream {
        return match state.runtime.chat_stream(request).await {
            Ok(chunks) => {
                tracing::debug!(model = %model, "chat stream completed");
                sse_response(&chunks)
            }
            Err(e) => {
                tracing::warn!(model = %model, error = %e, "chat stream failed");
                error_response(&e)
            }
        };
    }
    match state.runtime.chat(request).await {
        Ok(reply) => {
            tracing::debug!(model = %model, "chat completion completed");
            let body = serde_json::json!({
                "id": format!("chatcmpl-{}", now_unix_secs()),
                "object": "chat.completion",
                "created": now_unix_secs(),
                "model": model,
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": reply.text },
                    "finish_reason": "stop",
                }],
                "usage": reply.usage,
            });
            Json(body).into_response()
        }
        Err(e) => {
            tracing::warn!(model = %model, error = %e, "chat completion failed");
            error_response(&e)
        }
    }
}

async fn research(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<ResearchRequest>,
) -> Response {
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        return resp;
    }
    let limit = req.limit.unwrap_or(10);
    tracing::debug!(connector = %req.connector, query = %req.query, limit = limit, "research request");
    match state
        .runtime
        .research(&req.connector, &req.query, limit)
        .await
    {
        Ok(records) => {
            tracing::debug!(connector = %req.connector, count = records.len(), "research completed");
            Json(serde_json::json!({ "evidence": records })).into_response()
        }
        Err(e) => {
            tracing::warn!(connector = %req.connector, error = %e, "research failed");
            error_response(&e)
        }
    }
}

async fn fetch(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<FetchRequest>,
) -> Response {
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        return resp;
    }
    tracing::debug!(connector = %req.connector, url = %req.url, "fetch request");
    // SSRF guard: validate the URL against the egress policy before fetching.
    let resolver = SystemDnsResolver;
    if let Err(e) = validate_egress_url(&req.url, &state.config.egress, &resolver) {
        tracing::warn!(connector = %req.connector, url = %req.url, error = %e, "fetch egress validation failed");
        return error_response(&e);
    }
    let url = match url::Url::parse(&req.url) {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!(connector = %req.connector, url = %req.url, error = %e, "fetch invalid url");
            return error_response(&WebGateError::InvalidRequest(format!("invalid url: {e}")));
        }
    };
    match state.runtime.fetch_evidence(&req.connector, url).await {
        Ok(record) => {
            tracing::debug!(connector = %req.connector, url = %req.url, "fetch completed");
            Json(serde_json::json!({ "evidence": record })).into_response()
        }
        Err(e) => {
            tracing::warn!(connector = %req.connector, url = %req.url, error = %e, "fetch failed");
            error_response(&e)
        }
    }
}

async fn crawl(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<CrawlRequest>,
) -> Response {
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        return resp;
    }
    tracing::debug!(url = %req.url, "crawl request");
    // SSRF guard: validate the URL against the egress policy before crawling.
    let resolver = SystemDnsResolver;
    if let Err(e) = validate_egress_url(&req.url, &state.config.egress, &resolver) {
        tracing::warn!(url = %req.url, error = %e, "crawl egress validation failed");
        return error_response(&e);
    }
    let url = match url::Url::parse(&req.url) {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!(url = %req.url, error = %e, "crawl invalid url");
            return error_response(&WebGateError::InvalidRequest(format!("invalid url: {e}")));
        }
    };
    match state.runtime.crawl(url).await {
        Ok(output) => {
            tracing::debug!(url = %req.url, success = output.success, "crawl completed");
            Json(serde_json::json!({ "crawl": output })).into_response()
        }
        Err(e) => {
            tracing::warn!(url = %req.url, error = %e, "crawl failed");
            error_response(&e)
        }
    }
}

/// Enforce the optional bearer token. Returns an error response when the
/// token is configured and the request does not present it.
fn ensure_authorized(headers: &HeaderMap, config: &ApiConfig) -> Result<(), Response> {
    let Some(expected) = &config.auth_token else {
        return Ok(());
    };
    let provided = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    match provided {
        Some(token) if token == expected => Ok(()),
        _ => Err((
            StatusCode::UNAUTHORIZED,
            Json(OpenAiErrorEnvelope {
                error: OpenAiError {
                    message: "a valid bearer token is required".to_string(),
                    error_type: "authentication_error".to_string(),
                    code: Some("unauthorized".to_string()),
                },
            }),
        )
            .into_response()),
    }
}

/// Format chunks as a `text/event-stream` body. The runtime currently collects
/// chunks before responding; true incremental streaming arrives with providers
/// that support token-level streaming.
fn sse_response(chunks: &[ChatCompletionChunk]) -> Response {
    let mut body = String::new();
    for chunk in chunks {
        if let Ok(json) = serde_json::to_string(chunk) {
            body.push_str("data: ");
            body.push_str(&json);
            body.push_str("\n\n");
        }
    }
    body.push_str("data: [DONE]\n\n");
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
        body,
    )
        .into_response()
}

/// Map a `WebGateError` onto an OpenAI-style error envelope and status code.
fn error_response(e: &WebGateError) -> Response {
    let (status, code) = match e {
        WebGateError::BackendNotConfigured(_) => {
            (StatusCode::SERVICE_UNAVAILABLE, "provider_not_configured")
        }
        WebGateError::InvalidRequest(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
        WebGateError::PolicyDenied(_) => (StatusCode::FORBIDDEN, "policy_denied"),
        WebGateError::Timeout(_) => (StatusCode::GATEWAY_TIMEOUT, "timeout"),
        WebGateError::CompletionUnknown(_) => (StatusCode::CONFLICT, "completion_unknown"),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "server_error"),
    };
    let body = OpenAiErrorEnvelope {
        error: OpenAiError {
            message: e.to_string(),
            error_type: "server_error".to_string(),
            code: Some(code.to_string()),
        },
    };
    (status, Json(body)).into_response()
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use std::time::Duration;
    use tower::ServiceExt;
    use webgate_connectors::ConnectorRegistry;
    use webgate_core::{ChatMessage, OpenAiErrorEnvelope};
    use webgate_providers::ProviderRegistry;
    use webgate_runtime::{RuntimeLimits, Scheduler};

    fn test_runtime() -> WebGateRuntime {
        WebGateRuntime::new(
            ProviderRegistry::new(),
            ConnectorRegistry::new(),
            Scheduler::new(RuntimeLimits::new(4, 4, 4), Duration::from_secs(30)),
            None,
        )
    }

    fn test_config() -> ApiConfig {
        ApiConfig::default()
    }

    fn chat_request(model: &str) -> ChatCompletionRequest {
        ChatCompletionRequest {
            model: model.to_string(),
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: serde_json::json!("hello"),
            }],
            stream: false,
            temperature: None,
            top_p: None,
            max_tokens: None,
            max_completion_tokens: None,
            stop: None,
            n: None,
            user: None,
        }
    }

    #[tokio::test]
    async fn health_returns_ok() {
        let app = router(test_runtime(), test_config());
        let req = Request::builder()
            .uri("/health")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = to_bytes(res.into_body(), 1024).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["status"], "ok");
        assert_eq!(value["service"], "webgate");
    }

    #[tokio::test]
    async fn models_returns_empty_list() {
        let app = router(test_runtime(), test_config());
        let req = Request::builder()
            .uri("/v1/models")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = to_bytes(res.into_body(), 1024).await.unwrap();
        let list: ModelListResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(list.object, "list");
        assert!(list.data.is_empty());
    }

    #[tokio::test]
    async fn chat_returns_provider_not_configured() {
        let app = router(test_runtime(), test_config());
        let req = Request::builder()
            .method("POST")
            .uri("/v1/chat/completions")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_vec(&chat_request("test-model")).unwrap(),
            ))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = to_bytes(res.into_body(), 1024).await.unwrap();
        let envelope: OpenAiErrorEnvelope = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(envelope.error.error_type, "server_error");
        assert_eq!(
            envelope.error.code.as_deref(),
            Some("provider_not_configured")
        );
        assert!(envelope.error.message.contains("test-model"));
    }

    #[tokio::test]
    async fn auth_rejects_missing_token() {
        let config = ApiConfig {
            auth_token: Some("secret".to_string()),
            egress: EgressPolicy::default(),
        };
        let app = router(test_runtime(), config);
        let req = Request::builder()
            .uri("/v1/models")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn auth_accepts_valid_token() {
        let config = ApiConfig {
            auth_token: Some("secret".to_string()),
            egress: EgressPolicy::default(),
        };
        let app = router(test_runtime(), config);
        let req = Request::builder()
            .uri("/v1/models")
            .header("authorization", "Bearer secret")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn health_is_public_even_with_auth() {
        let config = ApiConfig {
            auth_token: Some("secret".to_string()),
            egress: EgressPolicy::default(),
        };
        let app = router(test_runtime(), config);
        let req = Request::builder()
            .uri("/health")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn fetch_rejects_ssrf_target() {
        let app = router(test_runtime(), test_config());
        let req = Request::builder()
            .method("POST")
            .uri("/v1/fetch")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_vec(&FetchRequest {
                    connector: "github".to_string(),
                    url: "http://127.0.0.1/admin".to_string(),
                })
                .unwrap(),
            ))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        // Loopback is rejected by the default egress policy (PolicyDenied).
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let bytes = to_bytes(res.into_body(), 1024).await.unwrap();
        let envelope: OpenAiErrorEnvelope = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(envelope.error.code.as_deref(), Some("policy_denied"));
    }
}
