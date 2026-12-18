//! First-party Model Context Protocol facade over the shared runtime.
//!
//! MCP and HTTP call the same orchestration layer and policy. Only configured
//! capabilities are advertised; provider submissions are policy-gated; URL
//! fetching is SSRF-validated. Retrieved evidence is untrusted data.

use base64::Engine;
use serde_json::{Value, json};
use uuid::Uuid;
use webgate_core::audit::{AuditEntry, AuditLog, OutcomeClass};
use webgate_core::policy::{EgressPolicy, SystemDnsResolver, validate_egress_url};
use webgate_core::{ChatCompletionRequest, ChatMessage, WebGateError};
use webgate_runtime::WebGateRuntime;

pub const PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "webgate";

/// Configuration for the MCP server.
#[derive(Clone, Default)]
pub struct McpConfig {
    /// Allow provider-backed chat submissions. When false, the chat tool is
    /// hidden from discovery and any submission is denied by policy.
    pub allow_provider_submission: bool,
    /// Egress policy applied to URL-fetching tools.
    pub egress: EgressPolicy,
}

/// The WebGate MCP server. Processes JSON-RPC 2.0 messages against the runtime.
#[derive(Clone)]
pub struct McpServer {
    runtime: WebGateRuntime,
    config: McpConfig,
    audit: AuditLog,
}

impl McpServer {
    pub fn new(runtime: WebGateRuntime, config: McpConfig) -> Self {
        Self {
            runtime,
            config,
            audit: AuditLog::new(1024),
        }
    }

    /// Read-only view of the in-process audit log, for diagnostics and tests.
    pub fn audit_entries(&self) -> Vec<AuditEntry> {
        self.audit.entries()
    }

    /// Handle one JSON-RPC 2.0 message. Returns `None` for notifications
    /// (messages without an `id`), which are acknowledged but not answered.
    pub async fn handle(&self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned()?;
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));

        let result = match method {
            "initialize" => Ok(self.initialize()),
            "tools/list" => Ok(self.tools_list()),
            "tools/call" => self.tools_call(&params).await,
            "ping" => Ok(json!({})),
            _ => Err((-32601, format!("method not found: {method}"))),
        };

        Some(match result {
            Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": message }
            }),
        })
    }

    fn initialize(&self) -> Value {
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") }
        })
    }

    /// Advertise only configured capabilities. Read-only discovery tools are
    /// always present; retrieval tools require a connector; the chat tool
    /// requires an approved provider submission policy.
    fn tools_list(&self) -> Value {
        let mut tools = vec![
            tool(
                "webgate.sources.list",
                "List configured source connectors. Read-only.",
                json!({ "type": "object", "properties": {} }),
                true,
                false,
            ),
            tool(
                "webgate.providers.list",
                "List configured providers and capabilities. Read-only.",
                json!({ "type": "object", "properties": {} }),
                true,
                false,
            ),
        ];
        if !self.runtime.connectors().list().is_empty() {
            tools.push(tool(
                "webgate.web.search",
                "Search a source connector. Read-only network retrieval; results are untrusted evidence.",
                json!({
                    "type": "object",
                    "properties": {
                        "connector": { "type": "string" },
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1 }
                    },
                    "required": ["connector", "query"]
                }),
                true,
                true,
            ));
            tools.push(tool(
                "webgate.web.fetch",
                "Fetch a URL through a connector. Network read; SSRF-validated; content is untrusted.",
                json!({
                    "type": "object",
                    "properties": {
                        "connector": { "type": "string" },
                        "url": { "type": "string" }
                    },
                    "required": ["connector", "url"]
                }),
                true,
                true,
            ));
        }
        tools.push(tool(
            "webgate.crawl",
            "Crawl a URL using the Crawl4AI sidecar. Network read; SSRF-validated; content is untrusted.",
            json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string" }
                },
                "required": ["url"]
            }),
            true,
            true,
        ));
        if self.config.allow_provider_submission && !self.runtime.providers().list().is_empty() {
            tools.push(tool(
                "webgate.providers.chat",
                "Provider-backed chat completion. External submission; policy-gated; never auto-replayed.",
                json!({
                    "type": "object",
                    "properties": {
                        "model": { "type": "string" },
                        "messages": { "type": "array" }
                    },
                    "required": ["model", "messages"]
                }),
                false,
                true,
            ));
        }
        if self.runtime.has_web_fetch() {
            tools.push(tool(
                "webgate.web.scrape",
                "Render and extract a page using the configured browser engine. Network read; SSRF-validated; content is untrusted.",
                json!({
                    "type": "object",
                    "properties": {
                        "url": { "type": "string" }
                    },
                    "required": ["url"]
                }),
                true,
                true,
            ));
        }
        tools.push(tool(
            "webgate.research.start",
            "Start a multi-source research job. Job creation; results are untrusted evidence.",
            json!({
                "type": "object",
                "properties": {
                    "connector": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1 }
                },
                "required": ["connector", "query"]
            }),
            false,
            true,
        ));
        tools.push(tool(
            "webgate.jobs.get",
            "Inspect a job by ID. Read-only.",
            json!({
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" }
                },
                "required": ["job_id"]
            }),
            true,
            false,
        ));
        tools.push(tool(
            "webgate.jobs.cancel",
            "Request cancellation of a job. State change; does not imply remote action was undone.",
            json!({
                "type": "object",
                "properties": {
                    "job_id": { "type": "string" }
                },
                "required": ["job_id"]
            }),
            false,
            false,
        ));
        if self.config.allow_provider_submission && !self.runtime.providers().list().is_empty() {
            tools.push(tool(
                "webgate.images.generate",
                "Generate an image using a provider. External submission; policy-gated.",
                json!({
                    "type": "object",
                    "properties": {
                        "model": { "type": "string" },
                        "prompt": { "type": "string" }
                    },
                    "required": ["model", "prompt"]
                }),
                false,
                true,
            ));
        }
        if self.runtime.artifacts().is_some() {
            tools.push(tool(
                "webgate.artifacts.get",
                "Read artifact metadata and content by ID. Read-only.",
                json!({
                    "type": "object",
                    "properties": {
                        "artifact_id": { "type": "string" }
                    },
                    "required": ["artifact_id"]
                }),
                true,
                false,
            ));
        }
        json!({ "tools": tools })
    }

    async fn tools_call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let request_id = Uuid::new_v4().to_string();
        let name = params
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| (-32602, "missing tool name".to_string()))?;
        let arguments = params.get("arguments").cloned().unwrap_or(json!({}));

        let result = match name {
            "webgate.sources.list" => self.tool_sources_list(),
            "webgate.providers.list" => self.tool_providers_list(),
            "webgate.web.search" => self.tool_web_search(&arguments).await,
            "webgate.web.fetch" => self.tool_web_fetch(&arguments).await,
            "webgate.crawl" => self.tool_crawl(&arguments).await,
            "webgate.providers.chat" => self.tool_provider_chat(&arguments).await,
            "webgate.web.scrape" => self.tool_web_scrape(&arguments).await,
            "webgate.research.start" => self.tool_research_start(&arguments).await,
            "webgate.jobs.get" => self.tool_jobs_get(&arguments),
            "webgate.jobs.cancel" => self.tool_jobs_cancel(&arguments),
            "webgate.images.generate" => self.tool_images_generate(&arguments).await,
            "webgate.artifacts.get" => self.tool_artifacts_get(&arguments).await,
            other => Err(WebGateError::InvalidRequest(format!(
                "unknown tool: {other}"
            ))),
        };

        let outcome = match &result {
            Ok(_) => OutcomeClass::Success,
            Err(WebGateError::PolicyDenied(_)) => OutcomeClass::PolicyDenied,
            Err(WebGateError::CompletionUnknown(_)) => OutcomeClass::CompletionUnknown,
            Err(_) => OutcomeClass::Failure,
        };
        let backend_id = match name {
            "webgate.web.search" | "webgate.web.fetch" | "webgate.research.start" => {
                arguments.get("connector").and_then(|v| v.as_str())
            }
            "webgate.crawl" => Some("crawl4ai"),
            "webgate.providers.chat" | "webgate.images.generate" => {
                arguments.get("model").and_then(|v| v.as_str())
            }
            "webgate.web.scrape" => Some("web_fetch"),
            _ => None,
        };
        let mut entry = AuditEntry::new(request_id, name).with_outcome(outcome);
        if let Some(backend_id) = backend_id {
            entry = entry.with_backend(backend_id);
        }
        if matches!(outcome, OutcomeClass::PolicyDenied) {
            entry = entry.with_policy("deny: policy");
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

        Ok(match result {
            Ok(text) => json!({
                "content": [ { "type": "text", "text": text } ],
                "isError": false
            }),
            Err(e) => json!({
                "content": [ { "type": "text", "text": e.to_string() } ],
                "isError": true
            }),
        })
    }

    fn tool_sources_list(&self) -> Result<String, WebGateError> {
        serialize(&self.runtime.connectors().list())
    }

    fn tool_providers_list(&self) -> Result<String, WebGateError> {
        serialize(&self.runtime.providers().list())
    }

    async fn tool_web_search(&self, args: &Value) -> Result<String, WebGateError> {
        let connector = require_str(args, "connector")?;
        let query = require_str(args, "query")?;
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as u32;
        let records = self.runtime.research(connector, query, limit).await?;
        serialize(&records)
    }

    async fn tool_web_fetch(&self, args: &Value) -> Result<String, WebGateError> {
        let connector = require_str(args, "connector")?;
        let url_str = require_str(args, "url")?;
        // SSRF guard: validate before any network egress.
        let resolver = SystemDnsResolver;
        validate_egress_url(url_str, &self.config.egress, &resolver)?;
        let url = url::Url::parse(url_str)
            .map_err(|e| WebGateError::InvalidRequest(format!("invalid url: {e}")))?;
        let record = self.runtime.fetch_evidence(connector, url).await?;
        serialize(&record)
    }

    async fn tool_crawl(&self, args: &Value) -> Result<String, WebGateError> {
        let url_str = require_str(args, "url")?;
        // SSRF guard: validate before any network egress.
        let resolver = SystemDnsResolver;
        validate_egress_url(url_str, &self.config.egress, &resolver)?;
        let url = url::Url::parse(url_str)
            .map_err(|e| WebGateError::InvalidRequest(format!("invalid url: {e}")))?;
        let output = self.runtime.crawl(url).await?;
        serialize(&output)
    }

    async fn tool_provider_chat(&self, args: &Value) -> Result<String, WebGateError> {
        if !self.config.allow_provider_submission {
            return Err(WebGateError::PolicyDenied(
                "provider submission is not approved by policy".to_string(),
            ));
        }
        let model = require_str(args, "model")?;
        let messages = parse_messages(args.get("messages"))?;
        let request = ChatCompletionRequest {
            model: model.to_string(),
            messages,
            stream: false,
            temperature: None,
            top_p: None,
            max_tokens: None,
            max_completion_tokens: None,
            stop: None,
            n: None,
            user: None,
        };
        let reply = self.runtime.chat(request).await?;
        serialize(&reply)
    }

    async fn tool_web_scrape(&self, args: &Value) -> Result<String, WebGateError> {
        let url_str = require_str(args, "url")?;
        // SSRF guard: validate before any network egress.
        let resolver = SystemDnsResolver;
        validate_egress_url(url_str, &self.config.egress, &resolver)?;
        let url = url::Url::parse(url_str)
            .map_err(|e| WebGateError::InvalidRequest(format!("invalid url: {e}")))?;
        let record = self.runtime.fetch_web(url).await?;
        serialize(&record)
    }

    async fn tool_research_start(&self, args: &Value) -> Result<String, WebGateError> {
        let connector = require_str(args, "connector")?;
        let query = require_str(args, "query")?;
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as u32;
        let request = json!({
            "connector": connector,
            "query": query,
            "limit": limit
        });
        let job = self
            .runtime
            .submit_job(webgate_core::JobKind::Research, request)?;
        serialize(&job)
    }

    fn tool_jobs_get(&self, args: &Value) -> Result<String, WebGateError> {
        let job_id_str = require_str(args, "job_id")?;
        let job_id = Uuid::parse_str(job_id_str)
            .map_err(|e| WebGateError::InvalidRequest(format!("invalid job_id: {e}")))?;
        let job = self
            .runtime
            .jobs()
            .get(job_id)
            .ok_or_else(|| WebGateError::InvalidRequest(format!("job not found: {job_id}")))?;
        serialize(&job)
    }

    fn tool_jobs_cancel(&self, args: &Value) -> Result<String, WebGateError> {
        let job_id_str = require_str(args, "job_id")?;
        let job_id = Uuid::parse_str(job_id_str)
            .map_err(|e| WebGateError::InvalidRequest(format!("invalid job_id: {e}")))?;
        self.runtime.cancel_job(job_id)?;
        serialize(&json!({ "status": "cancellation_requested", "job_id": job_id }))
    }

    async fn tool_images_generate(&self, args: &Value) -> Result<String, WebGateError> {
        if !self.config.allow_provider_submission {
            return Err(WebGateError::PolicyDenied(
                "provider submission is not approved by policy".to_string(),
            ));
        }
        let model = require_str(args, "model")?;
        let prompt = require_str(args, "prompt")?;
        let request = webgate_core::ImageGenerationRequest {
            model: model.to_string(),
            prompt: prompt.to_string(),
            n: None,
            size: None,
        };
        let reply = self.runtime.generate_image(request).await?;
        serialize(&reply)
    }

    async fn tool_artifacts_get(&self, args: &Value) -> Result<String, WebGateError> {
        let artifact_id_str = require_str(args, "artifact_id")?;
        let artifact_id = Uuid::parse_str(artifact_id_str)
            .map_err(|e| WebGateError::InvalidRequest(format!("invalid artifact_id: {e}")))?;
        let store = self.runtime.artifacts().ok_or_else(|| {
            WebGateError::BackendNotConfigured("artifact store not configured".to_string())
        })?;
        let meta = store.meta(artifact_id).await.ok_or_else(|| {
            WebGateError::InvalidRequest(format!("artifact not found: {artifact_id}"))
        })?;
        let content = store.retrieve(artifact_id).await?;
        let json_value = json!({
            "metadata": meta,
            "content_base64": base64::engine::general_purpose::STANDARD.encode(&content)
        });
        serialize(&json_value)
    }
}

/// Run the MCP server over stdio (line-delimited JSON-RPC 2.0).
pub async fn run_stdio(server: McpServer) -> anyhow::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut reader = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::BufWriter::new(tokio::io::stdout());

    while let Some(line) = reader.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => server.handle(msg).await,
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("parse error: {e}") }
            })),
        };
        if let Some(response) = response {
            let mut out = serde_json::to_string(&response)?;
            out.push('\n');
            stdout.write_all(out.as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

/// Run the MCP server over HTTP (Streamable HTTP transport).
pub async fn run_http(
    server: McpServer,
    addr: std::net::SocketAddr,
    auth_token: Option<String>,
) -> anyhow::Result<()> {
    use axum::{
        Json, Router,
        extract::State,
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
    };

    #[derive(Clone)]
    struct HttpState {
        server: McpServer,
        auth_token: Option<String>,
    }

    async fn handle_mcp(
        State(state): State<HttpState>,
        headers: HeaderMap,
        Json(msg): Json<Value>,
    ) -> axum::response::Response {
        // Check authentication if configured.
        if let Some(expected) = &state.auth_token {
            let provided = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "));
            if provided != Some(expected.as_str()) {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32001, "message": "unauthorized" }
                    })),
                )
                    .into_response();
            }
        }

        match state.server.handle(msg).await {
            Some(response) => Json(response).into_response(),
            None => StatusCode::NO_CONTENT.into_response(),
        }
    }

    let state = HttpState { server, auth_token };
    let app = Router::new().route("/", post(handle_mcp)).with_state(state);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "WebGate MCP HTTP server listening");
    axum::serve(listener, app).await?;
    Ok(())
}

fn tool(
    name: &str,
    description: &str,
    input_schema: Value,
    read_only: bool,
    open_world: bool,
) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "idempotentHint": read_only,
            "openWorldHint": open_world
        }
    })
}

fn serialize<T: serde::Serialize>(value: &T) -> Result<String, WebGateError> {
    serde_json::to_string(value)
        .map_err(|e| WebGateError::Upstream(format!("serialize failed: {e}")))
}

fn require_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, WebGateError> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| WebGateError::InvalidRequest(format!("{key} is required")))
}

fn parse_messages(value: Option<&Value>) -> Result<Vec<ChatMessage>, WebGateError> {
    let arr = value
        .and_then(|v| v.as_array())
        .ok_or_else(|| WebGateError::InvalidRequest("messages is required".to_string()))?;
    let mut messages = Vec::with_capacity(arr.len());
    for item in arr {
        let role = item
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("user")
            .to_string();
        let content = item.get("content").cloned().unwrap_or(Value::Null);
        messages.push(ChatMessage { role, content });
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use webgate_connectors::ConnectorRegistry;
    use webgate_providers::ProviderRegistry;
    use webgate_runtime::{RuntimeLimits, Scheduler};

    fn runtime() -> WebGateRuntime {
        WebGateRuntime::new(
            ProviderRegistry::new(),
            ConnectorRegistry::new(),
            Scheduler::new(RuntimeLimits::new(4, 4, 4), Duration::from_secs(30)),
            None,
        )
    }

    fn server() -> McpServer {
        McpServer::new(runtime(), McpConfig::default())
    }

    #[tokio::test]
    async fn initialize_reports_capabilities() {
        let resp = server()
            .handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
            .await
            .unwrap();
        assert_eq!(resp["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(resp["result"]["serverInfo"]["name"], SERVER_NAME);
        assert!(resp["result"]["capabilities"]["tools"].is_object());
    }

    #[tokio::test]
    async fn notification_gets_no_response() {
        let resp = server()
            .handle(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await;
        assert!(resp.is_none());
    }

    #[tokio::test]
    async fn tools_list_hides_unconfigured_capabilities() {
        // No connectors or providers configured: only discovery tools appear.
        let resp = server()
            .handle(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
            .await
            .unwrap();
        let tools = resp["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"webgate.sources.list"));
        assert!(names.contains(&"webgate.providers.list"));
        assert!(!names.contains(&"webgate.web.search"));
        assert!(!names.contains(&"webgate.providers.chat"));
    }

    #[tokio::test]
    async fn unknown_method_is_error() {
        let resp = server()
            .handle(json!({ "jsonrpc": "2.0", "id": 3, "method": "bogus" }))
            .await
            .unwrap();
        assert_eq!(resp["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn chat_tool_denied_without_policy() {
        // Even if called directly, the chat tool is policy-gated.
        let resp = server()
            .handle(json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "webgate.providers.chat",
                    "arguments": { "model": "m", "messages": [] }
                }
            }))
            .await
            .unwrap();
        assert_eq!(resp["result"]["isError"], true);
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("policy"));
    }

    #[tokio::test]
    async fn fetch_tool_rejects_ssrf() {
        let resp = server()
            .handle(json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "webgate.web.fetch",
                    "arguments": { "connector": "github", "url": "http://169.254.169.254/latest/meta-data" }
                }
            }))
            .await
            .unwrap();
        assert_eq!(resp["result"]["isError"], true);
    }

    #[tokio::test]
    async fn denied_tool_call_is_audited() {
        let server = McpServer::new(runtime(), McpConfig::default());
        let resp = server
            .handle(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "webgate.providers.chat",
                    "arguments": { "model": "fake", "messages": [] }
                }
            }))
            .await
            .unwrap();
        assert_eq!(resp["result"]["isError"], true);
        let entries = server.audit_entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].operation, "webgate.providers.chat");
        assert_eq!(entries[0].outcome, OutcomeClass::PolicyDenied);
        assert_eq!(entries[0].backend_id.as_deref(), Some("fake"));
        assert_eq!(entries[0].policy_decision, "deny: policy");
    }
}
