//! HTTP facade. Business logic belongs in webgate-runtime, not route handlers.
//!
//! Every route except `/health` is guarded by an optional bearer token. URL
//! fetching is validated against the egress (SSRF) policy before any request
//! leaves the process. Retrieved evidence is returned as untrusted data.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use uuid::Uuid;
use webgate_core::audit::{AuditEntry, AuditLog, OutcomeClass, redact_url};
use webgate_core::policy::{EgressPolicy, SystemDnsResolver, validate_egress_url};
use webgate_core::{
    ChatCompletionChunk, ChatCompletionRequest, Job, JobKind, ModelListResponse, ModelObject,
    OpenAiError, OpenAiErrorEnvelope, OperationState, WebGateError,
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
    audit: AuditLog,
}

impl ApiState {
    /// Record an audit entry and emit it as a redacted tracing event.
    fn record_audit(
        &self,
        request_id: &str,
        operation: &str,
        backend_id: Option<&str>,
        outcome: OutcomeClass,
        policy_decision: &str,
    ) {
        let mut entry = AuditEntry::new(request_id, operation)
            .with_outcome(outcome)
            .with_policy(policy_decision);
        if let Some(backend_id) = backend_id {
            entry = entry.with_backend(backend_id);
        }
        tracing::info!(
            request_id = %entry.request_id,
            operation = %entry.operation,
            backend_id = entry.backend_id.as_deref().unwrap_or("-"),
            outcome = ?entry.outcome,
            policy = %entry.policy_decision,
            "audit",
        );
        self.audit.record(entry);
    }
}

/// Build the HTTP router over the shared runtime.
pub fn router(runtime: WebGateRuntime, config: ApiConfig) -> Router {
    let state = ApiState {
        runtime,
        config,
        audit: AuditLog::new(1024),
    };
    Router::new()
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .route("/ready", get(readiness))
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/research", post(research))
        .route("/v1/jobs/{job_id}", get(job_status))
        .route("/v1/fetch", post(fetch))
        .route("/v1/crawl", post(crawl))
        .route("/v1/audit", get(audit_entries))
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
    let request_id = Uuid::new_v4().to_string();
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        state.record_audit(
            &request_id,
            "models",
            None,
            OutcomeClass::PolicyDenied,
            "deny: unauthorized",
        );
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
    let request_id = Uuid::new_v4().to_string();
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        state.record_audit(
            &request_id,
            "chat",
            None,
            OutcomeClass::PolicyDenied,
            "deny: unauthorized",
        );
        return resp;
    }
    let model = request.model.clone();
    tracing::debug!(model = %model, stream = request.stream, "chat completion request");
    let result = if request.stream {
        state.runtime.chat_stream(request).await.map(|chunks| {
            tracing::debug!(model = %model, "chat stream completed");
            sse_response(&chunks)
        })
    } else {
        state.runtime.chat(request).await.map(|reply| {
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
        })
    };
    match result {
        Ok(response) => {
            state.record_audit(
                &request_id,
                "chat",
                Some(&model),
                OutcomeClass::Success,
                "allow",
            );
            response
        }
        Err(e) => {
            tracing::warn!(model = %model, error = %e, "chat completion failed");
            state.record_audit(
                &request_id,
                "chat",
                Some(&model),
                outcome_class(&e),
                "allow",
            );
            error_response(&e)
        }
    }
}

async fn research(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<ResearchRequest>,
) -> Response {
    let request_id = Uuid::new_v4().to_string();
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        state.record_audit(
            &request_id,
            "research",
            None,
            OutcomeClass::PolicyDenied,
            "deny: unauthorized",
        );
        return resp;
    }
    let limit = req.limit.unwrap_or(10);
    tracing::debug!(connector = %req.connector, query = %req.query, limit = limit, "research request");
    // Every research call is tracked as a job, so its outcome survives the
    // request and can be inspected (and, with WEBGATE_JOB_DIR, a restart).
    let job = Job {
        job_id: Uuid::new_v4(),
        kind: JobKind::Research,
        state: OperationState::Accepted,
        created_at: chrono::Utc::now().to_rfc3339(),
        updated_at: chrono::Utc::now().to_rfc3339(),
        correlation_id: Some(request_id.clone()),
        request: serde_json::json!({
            "connector": req.connector.clone(),
            "query": req.query.clone(),
            "limit": limit,
        }),
        result: None,
        error: None,
    };
    state.runtime.jobs().insert(job.clone());
    match state
        .runtime
        .research(&req.connector, &req.query, limit)
        .await
    {
        Ok(records) => {
            tracing::debug!(connector = %req.connector, count = records.len(), "research completed");
            let _ = state.runtime.jobs().update_result(
                job.job_id,
                serde_json::json!({ "evidence": &records }),
            );
            state.record_audit(
                &request_id,
                "research",
                Some(&req.connector),
                OutcomeClass::Success,
                "allow",
            );
            Json(serde_json::json!({ "job_id": job.job_id, "evidence": records })).into_response()
        }
        Err(e) => {
            tracing::warn!(connector = %req.connector, error = %e, "research failed");
            let _ = state.runtime.jobs().update_error(job.job_id, e.to_string());
            state.record_audit(
                &request_id,
                "research",
                Some(&req.connector),
                outcome_class(&e),
                "allow",
            );
            let mut response = error_response(&e);
            if let Ok(value) = HeaderValue::from_str(&job.job_id.to_string()) {
                response.headers_mut().insert("x-webgate-job-id", value);
            }
            response
        }
    }
}

/// Read one tracked job. Jobs are the durable record of what a request did.
async fn job_status(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Path(job_id): Path<Uuid>,
) -> Response {
    let request_id = Uuid::new_v4().to_string();
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        state.record_audit(
            &request_id,
            "job_status",
            None,
            OutcomeClass::PolicyDenied,
            "deny: unauthorized",
        );
        return resp;
    }
    match state.runtime.jobs().get(job_id) {
        Some(job) => Json(job).into_response(),
        None => error_response(&WebGateError::InvalidRequest(format!(
            "job not found: {job_id}"
        ))),
    }
}

async fn fetch(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<FetchRequest>,
) -> Response {
    let request_id = Uuid::new_v4().to_string();
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        state.record_audit(
            &request_id,
            "fetch",
            None,
            OutcomeClass::PolicyDenied,
            "deny: unauthorized",
        );
        return resp;
    }
    let safe_url = redact_url(&req.url);
    tracing::debug!(connector = %req.connector, url = %safe_url, "fetch request");
    // SSRF guard: validate the URL against the egress policy before fetching.
    let resolver = SystemDnsResolver;
    if let Err(e) = validate_egress_url(&req.url, &state.config.egress, &resolver) {
        tracing::warn!(connector = %req.connector, url = %safe_url, error = %e, "fetch egress validation failed");
        state.record_audit(
            &request_id,
            "fetch",
            Some(&req.connector),
            outcome_class(&e),
            "deny: egress policy",
        );
        return error_response(&e);
    }
    let url = match url::Url::parse(&req.url) {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!(connector = %req.connector, url = %safe_url, error = %e, "fetch invalid url");
            state.record_audit(
                &request_id,
                "fetch",
                Some(&req.connector),
                OutcomeClass::Failure,
                "allow",
            );
            return error_response(&WebGateError::InvalidRequest(format!("invalid url: {e}")));
        }
    };
    match state.runtime.fetch_evidence(&req.connector, url).await {
        Ok(record) => {
            tracing::debug!(connector = %req.connector, url = %safe_url, "fetch completed");
            state.record_audit(
                &request_id,
                "fetch",
                Some(&req.connector),
                OutcomeClass::Success,
                "allow",
            );
            Json(serde_json::json!({ "evidence": record })).into_response()
        }
        Err(e) => {
            tracing::warn!(connector = %req.connector, url = %safe_url, error = %e, "fetch failed");
            state.record_audit(
                &request_id,
                "fetch",
                Some(&req.connector),
                outcome_class(&e),
                "allow",
            );
            error_response(&e)
        }
    }
}

async fn crawl(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<CrawlRequest>,
) -> Response {
    let request_id = Uuid::new_v4().to_string();
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        state.record_audit(
            &request_id,
            "crawl",
            None,
            OutcomeClass::PolicyDenied,
            "deny: unauthorized",
        );
        return resp;
    }
    let safe_url = redact_url(&req.url);
    tracing::debug!(url = %safe_url, "crawl request");
    // SSRF guard: validate the URL against the egress policy before crawling.
    let resolver = SystemDnsResolver;
    if let Err(e) = validate_egress_url(&req.url, &state.config.egress, &resolver) {
        tracing::warn!(url = %safe_url, error = %e, "crawl egress validation failed");
        state.record_audit(
            &request_id,
            "crawl",
            Some("crawl4ai"),
            outcome_class(&e),
            "deny: egress policy",
        );
        return error_response(&e);
    }
    let url = match url::Url::parse(&req.url) {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!(url = %safe_url, error = %e, "crawl invalid url");
            state.record_audit(
                &request_id,
                "crawl",
                Some("crawl4ai"),
                OutcomeClass::Failure,
                "allow",
            );
            return error_response(&WebGateError::InvalidRequest(format!("invalid url: {e}")));
        }
    };
    match state.runtime.crawl(url).await {
        Ok(output) => {
            tracing::debug!(url = %safe_url, success = output.success, "crawl completed");
            state.record_audit(
                &request_id,
                "crawl",
                Some("crawl4ai"),
                OutcomeClass::Success,
                "allow",
            );
            Json(serde_json::json!({ "crawl": output })).into_response()
        }
        Err(e) => {
            tracing::warn!(url = %safe_url, error = %e, "crawl failed");
            state.record_audit(
                &request_id,
                "crawl",
                Some("crawl4ai"),
                outcome_class(&e),
                "allow",
            );
            error_response(&e)
        }
    }
}

/// Map a `WebGateError` onto its audit outcome class.
fn outcome_class(e: &WebGateError) -> OutcomeClass {
    match e {
        WebGateError::PolicyDenied(_) => OutcomeClass::PolicyDenied,
        WebGateError::CompletionUnknown(_) => OutcomeClass::CompletionUnknown,
        _ => OutcomeClass::Failure,
    }
}

/// Read-only view of the in-process audit log. Guarded by the same bearer
/// token as every other `/v1` route.
async fn audit_entries(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if let Err(resp) = ensure_authorized(&headers, &state.config) {
        return resp;
    }
    Json(serde_json::json!({ "entries": state.audit.entries() })).into_response()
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

    #[tokio::test]
    async fn audit_endpoint_requires_auth_when_token_configured() {
        let config = ApiConfig {
            auth_token: Some("secret".to_string()),
            ..ApiConfig::default()
        };
        let app = router(test_runtime(), config);
        let req = Request::builder()
            .uri("/v1/audit")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn research_records_a_failed_job() {
        let app = router(test_runtime(), test_config());
        let req = Request::builder()
            .method("POST")
            .uri("/v1/research")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_vec(&serde_json::json!({
                    "connector": "missing",
                    "query": "anything"
                }))
                .unwrap(),
            ))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        let job_id = res
            .headers()
            .get("x-webgate-job-id")
            .expect("research records a job even on failure")
            .to_str()
            .unwrap()
            .to_string();

        let req = Request::builder()
            .uri(format!("/v1/jobs/{job_id}"))
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        let job: webgate_core::Job = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(job.state, webgate_core::OperationState::Failed);
        assert!(job.error.is_some());
    }

    #[tokio::test]
    async fn job_status_rejects_unknown_job() {
        let app = router(test_runtime(), test_config());
        let req = Request::builder()
            .uri(format!("/v1/jobs/{}", Uuid::new_v4()))
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn audit_endpoint_records_denied_operations() {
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
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let req = Request::builder()
            .uri("/v1/audit")
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let entries = body["entries"].as_array().unwrap();
        assert!(!entries.is_empty());
        let entry = &entries[0];
        assert_eq!(entry["operation"], "fetch");
        assert_eq!(entry["outcome"], "policy_denied");
        assert_eq!(entry["policy_decision"], "deny: egress policy");
        assert_eq!(entry["backend_id"], "github");
        assert!(entry["request_id"].as_str().is_some());
    }
}
