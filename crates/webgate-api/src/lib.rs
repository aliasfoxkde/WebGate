//! HTTP facade. Business logic belongs in webgate-runtime, not route handlers.

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use webgate_core::{
    ChatCompletionRequest, ModelListResponse, OpenAiError, OpenAiErrorEnvelope,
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
