//! HTTP facade. Business logic belongs in webgate-runtime, not route handlers.

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use webgate_core::{ChatCompletionRequest, ModelListResponse, OpenAiError, OpenAiErrorEnvelope};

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
    let body = OpenAiErrorEnvelope {
        error: OpenAiError {
            message: format!(
                "Model '{}' is not configured. Register an enabled provider adapter before submitting chat completions.",
                request.model
            ),
            error_type: "server_error".to_string(),
            code: Some("provider_not_configured".to_string()),
        },
    };
    (StatusCode::SERVICE_UNAVAILABLE, Json(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;
    use webgate_core::{ChatMessage, OpenAiErrorEnvelope};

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
}
