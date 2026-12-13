//! End-to-end integration tests: HTTP facade → runtime → registries → fake
//! adapters. These exercise the wired stack (routing, normalization, audit,
//! jobs) that unit tests with empty registries cannot reach.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use tower::ServiceExt;
use webgate_api::{ApiConfig, router};
use webgate_connectors::{
    ConnectorDescriptor, ConnectorRegistry, EvidenceRecord, SearchRequest, SourceConnector,
};
use webgate_core::evidence::content_hash;
use webgate_core::{ChatCompletionRequest, ChatMessage, Job, JobKind, OperationState};
use webgate_providers::{
    ProviderAdapter, ProviderCapabilities, ProviderDescriptor, ProviderRegistry, ProviderReply,
};
use webgate_runtime::{RuntimeLimits, Scheduler, WebGateRuntime};

struct EchoProvider;

#[async_trait]
impl ProviderAdapter for EchoProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: "echo".to_string(),
            display_name: "Echo".to_string(),
            enabled: true,
            capabilities: ProviderCapabilities {
                chat: true,
                streaming: true,
                ..Default::default()
            },
        }
    }

    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ProviderReply, webgate_core::WebGateError> {
        Ok(ProviderReply {
            text: format!("echo:{}", request.model),
            conversation_id: None,
            upstream_message_id: None,
            usage: None,
        })
    }
}

struct FakeConnector;

#[async_trait]
impl SourceConnector for FakeConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor {
            id: "fake".to_string(),
            display_name: "Fake".to_string(),
            enabled: true,
            supports_search: true,
            supports_fetch: true,
            supports_crawl: false,
        }
    }

    async fn search(
        &self,
        _request: SearchRequest,
    ) -> Result<Vec<EvidenceRecord>, webgate_core::WebGateError> {
        Ok(vec![EvidenceRecord {
            evidence_id: "ev-1".to_string(),
            connector_id: "fake".to_string(),
            source_id: None,
            canonical_url: url::Url::parse("https://example.com/page#frag").unwrap(),
            title: Some("Page".to_string()),
            author: None,
            published_at: None,
            retrieved_at: " 2026-01-01T00:00:00Z ".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("# Page".to_string()),
            content_hash: None,
            metadata: serde_json::json!({}),
        }])
    }

    async fn fetch(&self, url: url::Url) -> Result<EvidenceRecord, webgate_core::WebGateError> {
        Ok(EvidenceRecord {
            evidence_id: "ev-2".to_string(),
            connector_id: "fake".to_string(),
            source_id: None,
            canonical_url: url,
            title: Some("fetched".to_string()),
            author: None,
            published_at: None,
            retrieved_at: "2026-01-01T00:00:00Z".to_string(),
            content_type: Some("text/html".to_string()),
            markdown: Some("# fetched".to_string()),
            content_hash: None,
            metadata: serde_json::json!({}),
        })
    }
}

fn runtime() -> WebGateRuntime {
    let providers = ProviderRegistry::new();
    providers.register(Arc::new(EchoProvider));
    let connectors = ConnectorRegistry::new();
    connectors.register(Arc::new(FakeConnector));
    WebGateRuntime::new(
        providers,
        connectors,
        Scheduler::new(RuntimeLimits::new(4, 4, 4), Duration::from_secs(30)),
        None,
    )
}

fn config() -> ApiConfig {
    ApiConfig {
        max_request_bytes: 1024 * 1024,
        ..Default::default()
    }
}

fn chat_request(model: &str, stream: bool) -> ChatCompletionRequest {
    ChatCompletionRequest {
        model: model.to_string(),
        messages: vec![ChatMessage {
            role: "user".to_string(),
            content: serde_json::json!("hello"),
        }],
        stream,
        temperature: None,
        top_p: None,
        max_tokens: None,
        max_completion_tokens: None,
        stop: None,
        n: None,
        user: None,
    }
}

async fn post_json(
    app: axum::Router,
    uri: &str,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn get_json(app: axum::Router, uri: &str) -> (u16, serde_json::Value) {
    let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn chat_completion_end_to_end() {
    let app = router(runtime(), config());
    let (status, body) = post_json(
        app,
        "/v1/chat/completions",
        serde_json::to_value(chat_request("echo:gpt", false)).unwrap(),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["choices"][0]["message"]["content"], "echo:echo:gpt");
    assert_eq!(body["choices"][0]["finish_reason"], "stop");
}

#[tokio::test]
async fn chat_stream_end_to_end() {
    let app = router(runtime(), config());
    let req = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(&chat_request("echo:gpt", true)).unwrap(),
        ))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["content-type"], "text/event-stream");
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.contains("data: "), "missing SSE data line: {text}");
    assert!(
        text.contains("chat.completion.chunk"),
        "missing chunk: {text}"
    );
    assert!(text.ends_with("data: [DONE]\n\n"), "missing DONE: {text}");
}

#[tokio::test]
async fn models_lists_registered_provider() {
    let app = router(runtime(), config());
    let (status, body) = get_json(app, "/v1/models").await;
    assert_eq!(status, 200);
    assert_eq!(body["object"], "list");
    assert_eq!(body["data"][0]["id"], "echo");
}

#[tokio::test]
async fn research_normalizes_evidence() {
    let app = router(runtime(), config());
    let (status, body) = post_json(
        app,
        "/v1/research",
        serde_json::json!({ "connector": "fake", "query": "q", "limit": 5 }),
    )
    .await;
    assert_eq!(status, 200);
    let evidence = &body["evidence"][0];
    // Fragment stripped by canonicalization.
    assert_eq!(evidence["canonical_url"], "https://example.com/page");
    // Content hash computed from markdown when missing.
    assert_eq!(
        evidence["content_hash"],
        content_hash(b"# Page"),
        "content hash mismatch"
    );
    // Retrieval timestamp trimmed.
    assert_eq!(evidence["retrieved_at"], "2026-01-01T00:00:00Z");
}

#[tokio::test]
async fn fetch_ssrf_denied_and_audited() {
    let app = router(runtime(), config());
    let (status, body) = post_json(
        app.clone(),
        "/v1/fetch",
        serde_json::json!({ "connector": "fake", "url": "http://127.0.0.1/admin" }),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(body["error"]["code"], "policy_denied");

    // The denied attempt is recorded in the audit log.
    let (status, body) = get_json(app, "/v1/audit").await;
    assert_eq!(status, 200);
    let entries = body["entries"].as_array().unwrap();
    assert!(
        entries.iter().any(|e| e["operation"] == "fetch"
            && e["outcome"] == "policy_denied"
            && e["policy_decision"] == "deny: egress policy"),
        "missing audit entry: {entries:?}"
    );
}

#[tokio::test]
async fn jobs_endpoints() {
    let rt = runtime();
    let job_id = uuid::Uuid::new_v4();
    rt.jobs().insert(Job {
        job_id,
        kind: JobKind::Research,
        state: OperationState::Accepted,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
        correlation_id: None,
        request: serde_json::json!({}),
        result: None,
        error: None,
    });
    let app = router(rt, config());

    let (status, body) = get_json(app.clone(), "/v1/jobs").await;
    assert_eq!(status, 200);
    assert_eq!(body["jobs"].as_array().unwrap().len(), 1);

    let (status, body) = get_json(app.clone(), &format!("/v1/jobs/{job_id}")).await;
    assert_eq!(status, 200);
    assert_eq!(body["job"]["job_id"], job_id.to_string());
    assert_eq!(body["job"]["kind"], "research");

    let (status, _) = get_json(app, &format!("/v1/jobs/{}", uuid::Uuid::new_v4())).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn auth_required_when_token_set() {
    let config = ApiConfig {
        auth_token: Some("secret".to_string()),
        ..Default::default()
    };
    let app = router(runtime(), config);

    let (status, _) = get_json(app.clone(), "/v1/models").await;
    assert_eq!(status, 401);

    let req = Request::builder()
        .uri("/v1/models")
        .header("authorization", "Bearer secret")
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
}
