//! HTTP facade. Business logic belongs in webgate-runtime, not route handlers.

use axum::{
    Json, Router,
    extract::State,
    response::{
        IntoResponse,
        sse::{Event, Sse},
    },
    routing::{get, post},
};
use futures::stream;
use webgate_core::{
    ChatCompletionChoice, ChatCompletionChunk, ChatCompletionChunkChoice, ChatCompletionRequest,
    ChatCompletionResponse, ChatMessage, ModelListResponse, Usage,
};

#[derive(Clone, Default)]
struct ApiState;

pub fn router() -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat_completions))
        .with_state(ApiState)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "service": "webgate",
        "phase": "scaffold"
    }))
}

async fn models(State(_state): State<ApiState>) -> Json<ModelListResponse> {
    // Only registered, enabled providers/models will be listed once the
    // runtime registry is connected. Never advertise imaginary model IDs.
    Json(ModelListResponse {
        object: "list".to_string(),
        data: Vec::new(),
    })
}

async fn chat_completions(
    State(_state): State<ApiState>,
    Json(request): Json<ChatCompletionRequest>,
) -> impl IntoResponse {
    // Placeholder implementation - actual provider integration comes in WG-009
    let completion_id = format!("chatcmpl-{}", uuid::Uuid::new_v4());
    let created = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();

    if request.stream {
        // Streaming response using SSE
        let stream = stream::iter(vec![
            Ok::<_, std::convert::Infallible>(
                Event::default().data(
                    serde_json::to_string(&ChatCompletionChunk {
                        id: completion_id.clone(),
                        object: "chat.completion.chunk".to_string(),
                        created,
                        model: request.model.clone(),
                        choices: vec![ChatCompletionChunkChoice {
                            index: 0,
                            delta: ChatMessage {
                                role: "assistant".to_string(),
                                content: serde_json::json!("Streaming not yet implemented"),
                            },
                            finish_reason: Some("stop".to_string()),
                        }],
                    })
                    .unwrap(),
                ),
            ),
            Ok(Event::default().data("[DONE]")),
        ]);

        Sse::new(stream).into_response()
    } else {
        // Non-streaming response
        let response = ChatCompletionResponse {
            id: completion_id,
            object: "chat.completion".to_string(),
            created,
            model: request.model.clone(),
            choices: vec![ChatCompletionChoice {
                index: 0,
                message: ChatMessage {
                    role: "assistant".to_string(),
                    content: serde_json::json!(
                        "Provider not configured. Register a provider adapter in WG-009."
                    ),
                },
                finish_reason: Some("stop".to_string()),
            }],
            usage: Some(Usage {
                prompt_tokens: 10,
                completion_tokens: 20,
                total_tokens: 30,
            }),
        };
        Json(response).into_response()
    }
}

use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

/// Simple API key authentication middleware.
pub async fn auth_middleware(
    headers: HeaderMap,
    request: axum::extract::Request,
    next: Next,
) -> Result<Response, StatusCode> {
    // Check for Authorization header
    if let Some(auth_header) = headers.get("authorization") {
        if let Ok(auth_str) = auth_header.to_str() {
            if auth_str.starts_with("Bearer ") {
                // In a production implementation, validate the token here
                // For now, accept any bearer token
                return Ok(next.run(request).await);
            }
        }
    }

    // Allow health endpoint without auth
    if request.uri().path() == "/health" {
        return Ok(next.run(request).await);
    }

    Err(StatusCode::UNAUTHORIZED)
}

/// SSRF protection: validate that a URL is safe to fetch.
pub fn validate_url_for_ssrf(url: &url::Url) -> Result<(), String> {
    // Block private IP ranges and localhost
    match url.host_str() {
        Some(host) => {
            if host == "localhost" || host == "127.0.0.1" || host == "::1" {
                return Err("localhost URLs are not allowed".to_string());
            }

            // Check for private IP ranges
            if let Ok(ip) = host.parse::<std::net::IpAddr>() {
                match ip {
                    std::net::IpAddr::V4(ipv4) => {
                        if ipv4.is_loopback() || ipv4.is_private() || ipv4.is_link_local() {
                            return Err("private IP addresses are not allowed".to_string());
                        }
                    }
                    std::net::IpAddr::V6(ipv6) => {
                        if ipv6.is_loopback() || ipv6.is_unique_local() {
                            return Err("private IPv6 addresses are not allowed".to_string());
                        }
                    }
                }
            }

            Ok(())
        }
        None => Err("invalid URL".to_string()),
    }
}

/// Audit log entry.
#[derive(Clone, Debug, serde::Serialize)]
pub struct AuditEntry {
    pub timestamp: String,
    pub action: String,
    pub connector_id: Option<String>,
    pub url: Option<String>,
    pub status: String,
}

/// Simple audit logger (in production, this would write to a persistent store).
pub fn log_audit_entry(entry: AuditEntry) {
    tracing::info!(
        timestamp = %entry.timestamp,
        action = %entry.action,
        connector_id = ?entry.connector_id,
        url = ?entry.url,
        status = %entry.status,
        "audit"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use axum::http::StatusCode;
    use tower::ServiceExt;
    use webgate_core::ChatMessage;

    #[tokio::test]
    async fn health_returns_ok() {
        let app = router();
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
        let app = router();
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
        let app = router();
        let request = ChatCompletionRequest {
            model: "test-model".to_string(),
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
        };
        let req = Request::builder()
            .method("POST")
            .uri("/v1/chat/completions")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&request).unwrap()))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = to_bytes(res.into_body(), 1024).await.unwrap();
        let response: webgate_core::ChatCompletionResponse =
            serde_json::from_slice(&bytes).unwrap();
        assert_eq!(response.model, "test-model");
        assert_eq!(response.choices.len(), 1);
        assert!(
            response.choices[0]
                .message
                .content
                .as_str()
                .unwrap()
                .contains("Provider not configured")
        );
    }
}
