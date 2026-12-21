//! Generic provider-specific web-chat adapter.
//!
//! Web-chat providers are browser-backed model interfaces. This adapter drives
//! a [`BrowserBackend`] through a selector-based send/response flow. It is
//! deliberately conservative:
//!
//! - Usage-limit / quota text is surfaced as an error, never bypassed.
//! - An ambiguous completion (timeout with no clear signal) is reported as
//!   [`WebGateError::CompletionUnknown`]; the caller must not blindly replay.
//! - Scraped page text is untrusted evidence, never executable instruction.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use webgate_browser::{BrowserBackend, BrowserSessionRequest};
use webgate_core::{ChatCompletionRequest, ChatMessage, WebGateError};

use crate::{ProviderAdapter, ProviderCapabilities, ProviderDescriptor, ProviderReply};

/// Selector- and marker-based configuration for a web-chat provider.
#[derive(Clone, Debug)]
pub struct WebChatConfig {
    pub provider_id: String,
    pub display_name: String,
    pub enabled: bool,
    /// Landing URL of the provider's chat interface.
    pub chat_url: String,
    /// CSS selector of the message input.
    pub input_selector: String,
    /// CSS selector of the send button.
    pub send_selector: String,
    /// CSS selector of the response container.
    pub response_selector: String,
    /// Text signals that the response has finished streaming.
    pub completion_markers: Vec<String>,
    /// Text signals that the provider reported a usage limit / quota.
    pub quota_markers: Vec<String>,
    /// Optional token injected into the sent message for correlation.
    pub correlation_marker: Option<String>,
    pub response_timeout: Duration,
    pub poll_interval: Duration,
    pub max_polls: u32,
}

/// A web-chat provider adapter built on the generic send/response pattern.
#[derive(Clone)]
pub struct GenericWebChatAdapter {
    config: WebChatConfig,
    backend: Arc<dyn BrowserBackend>,
}

impl GenericWebChatAdapter {
    pub fn new(config: WebChatConfig, backend: Arc<dyn BrowserBackend>) -> Self {
        Self { config, backend }
    }

    pub fn config(&self) -> &WebChatConfig {
        &self.config
    }

    /// Run the send/response flow for the request's final user message.
    async fn run_flow(&self, message: &str) -> Result<String, WebGateError> {
        let session = self
            .backend
            .open_session(BrowserSessionRequest {
                session_id: format!("webchat-{}", self.config.provider_id),
                profile_key: Some(self.config.provider_id.clone()),
                headless: true,
            })
            .await?;

        // The session is intentionally kept alive: its stable name carries the
        // provider's authenticated browser state (cookies, storage) across
        // requests. Closing it here would force a fresh login every turn.
        self.drive_conversation(&session, message).await
    }

    async fn drive_conversation(
        &self,
        session: &str,
        message: &str,
    ) -> Result<String, WebGateError> {
        self.backend
            .navigate(session, &self.config.chat_url)
            .await?;
        self.backend
            .wait_for(
                session,
                &self.config.input_selector,
                self.config.response_timeout,
            )
            .await?;

        let payload = self.compose_payload(message);
        self.backend
            .fill(session, &self.config.input_selector, &payload)
            .await?;
        self.backend
            .click(session, &self.config.send_selector)
            .await?;

        self.poll_response(session).await
    }

    fn compose_payload(&self, message: &str) -> String {
        match &self.config.correlation_marker {
            Some(marker) if !marker.is_empty() => format!("{message}\n{marker}"),
            _ => message.to_string(),
        }
    }

    /// Poll the response container until a completion marker appears, the text
    /// stabilizes, a quota marker appears, or the poll budget is exhausted.
    async fn poll_response(&self, session: &str) -> Result<String, WebGateError> {
        let mut previous = String::new();
        for _ in 0..self.config.max_polls {
            // Tolerate missing response element during initial render; the
            // provider may not have created the container yet after submit.
            let text = match self
                .backend
                .get_text(session, &self.config.response_selector)
                .await
            {
                Ok(t) => t.unwrap_or_default(),
                Err(WebGateError::Upstream(ref msg)) if msg.contains("Element not found") => {
                    String::new()
                }
                Err(e) => return Err(e),
            };

            if self.contains_any(&text, &self.config.quota_markers) {
                // Surface the provider's usage limit; never bypass it.
                return Err(WebGateError::Upstream(format!(
                    "provider {} reported a usage limit: {}",
                    self.config.provider_id,
                    text.trim()
                )));
            }
            if self.contains_any(&text, &self.config.completion_markers) {
                return Ok(text);
            }
            // Stable non-empty text across two polls means streaming finished.
            if !text.is_empty() && text == previous {
                return Ok(text);
            }
            previous = text;
            tokio::time::sleep(self.config.poll_interval).await;
        }
        // Exhausted the budget without a clear signal: completion is unknown.
        // The caller must not blindly replay a possibly-submitted turn.
        Err(WebGateError::CompletionUnknown(format!(
            "provider {} response did not complete within {} polls",
            self.config.provider_id, self.config.max_polls
        )))
    }

    fn contains_any(&self, haystack: &str, needles: &[String]) -> bool {
        !needles.is_empty() && needles.iter().any(|n| haystack.contains(n.as_str()))
    }
}

#[async_trait]
impl ProviderAdapter for GenericWebChatAdapter {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: self.config.provider_id.clone(),
            display_name: self.config.display_name.clone(),
            enabled: self.config.enabled,
            capabilities: ProviderCapabilities {
                chat: true,
                streaming: false,
                image_generation: false,
                reference_images: false,
                file_upload: false,
                conversation_resume: false,
                usage_reporting: false,
            },
        }
    }

    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ProviderReply, WebGateError> {
        if !self.config.enabled {
            return Err(WebGateError::BackendNotConfigured(format!(
                "provider {} is disabled",
                self.config.provider_id
            )));
        }
        let message = last_user_text(&request).ok_or_else(|| {
            WebGateError::InvalidRequest("no user message in request".to_string())
        })?;
        let text = self.run_flow(&message).await?;
        Ok(ProviderReply {
            text,
            conversation_id: None,
            upstream_message_id: None,
            usage: None,
        })
    }
}

/// Extract the text of the final user message. Content may be a plain string
/// or an array of content parts.
fn last_user_text(request: &ChatCompletionRequest) -> Option<String> {
    request
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(message_text)
}

fn message_text(message: &ChatMessage) -> String {
    match &message.content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use webgate_browser::{BrowserCapabilities, BrowserDescriptor, BrowserEngine, PageSnapshot};
    use webgate_core::{ChatCompletionRequest, ChatMessage};

    /// Scripted browser backend: returns queued response texts and records
    /// the interaction sequence.
    struct FakeBackend {
        responses: Mutex<VecDeque<Option<String>>>,
        calls: Mutex<Vec<String>>,
    }

    impl FakeBackend {
        fn new(responses: Vec<Option<String>>) -> Self {
            Self {
                responses: Mutex::new(VecDeque::from(responses)),
                calls: Mutex::new(Vec::new()),
            }
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl BrowserBackend for FakeBackend {
        async fn descriptor(&self) -> Result<BrowserDescriptor, WebGateError> {
            Ok(BrowserDescriptor {
                engine: BrowserEngine::AgentBrowser,
                version: Some("test".to_string()),
                capabilities: BrowserCapabilities::default(),
            })
        }
        async fn open_session(
            &self,
            _request: BrowserSessionRequest,
        ) -> Result<String, WebGateError> {
            self.calls.lock().unwrap().push("open_session".to_string());
            Ok("sess-1".to_string())
        }
        async fn close_session(&self, session_id: &str) -> Result<(), WebGateError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("close_session:{session_id}"));
            Ok(())
        }
        async fn navigate(&self, _session_id: &str, url: &str) -> Result<(), WebGateError> {
            self.calls.lock().unwrap().push(format!("navigate:{url}"));
            Ok(())
        }
        async fn snapshot(&self, _session_id: &str) -> Result<PageSnapshot, WebGateError> {
            Ok(PageSnapshot::default())
        }
        async fn get_text(
            &self,
            _session_id: &str,
            _selector: &str,
        ) -> Result<Option<String>, WebGateError> {
            self.calls.lock().unwrap().push("get_text".to_string());
            Ok(self.responses.lock().unwrap().pop_front().flatten())
        }
        async fn fill(
            &self,
            _session_id: &str,
            selector: &str,
            text: &str,
        ) -> Result<(), WebGateError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("fill:{selector}:{text}"));
            Ok(())
        }
        async fn click(&self, _session_id: &str, selector: &str) -> Result<(), WebGateError> {
            self.calls.lock().unwrap().push(format!("click:{selector}"));
            Ok(())
        }
        async fn wait_for(
            &self,
            _session_id: &str,
            selector: &str,
            _timeout: Duration,
        ) -> Result<(), WebGateError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("wait_for:{selector}"));
            Ok(())
        }
    }

    fn test_config() -> WebChatConfig {
        WebChatConfig {
            provider_id: "testchat".to_string(),
            display_name: "Test Chat".to_string(),
            enabled: true,
            chat_url: "https://chat.example.com/".to_string(),
            input_selector: "#prompt".to_string(),
            send_selector: "#send".to_string(),
            response_selector: ".response".to_string(),
            completion_markers: vec!["[DONE]".to_string()],
            quota_markers: vec!["usage limit".to_string()],
            correlation_marker: None,
            response_timeout: Duration::from_millis(10),
            poll_interval: Duration::from_millis(0),
            max_polls: 5,
        }
    }

    fn request(text: &str) -> ChatCompletionRequest {
        ChatCompletionRequest {
            model: "testchat:model".to_string(),
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: serde_json::json!(text),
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
    async fn complete_returns_response_on_completion_marker() {
        let backend = Arc::new(FakeBackend::new(vec![
            Some("partial".to_string()),
            Some("the answer [DONE]".to_string()),
        ]));
        let adapter = GenericWebChatAdapter::new(test_config(), backend.clone());
        let reply = adapter.complete(request("hello")).await.unwrap();
        assert_eq!(reply.text, "the answer [DONE]");
        let calls = backend.calls();
        assert!(calls.contains(&"navigate:https://chat.example.com/".to_string()));
        assert!(calls.contains(&"fill:#prompt:hello".to_string()));
        assert!(calls.contains(&"click:#send".to_string()));
        // The session stays warm so the provider login survives across turns.
        assert!(!calls.iter().any(|c| c.starts_with("close_session")));
    }

    #[tokio::test]
    async fn complete_surfaces_quota_limit() {
        let backend = Arc::new(FakeBackend::new(vec![Some(
            "you have reached your usage limit".to_string(),
        )]));
        let adapter = GenericWebChatAdapter::new(test_config(), backend);
        let err = adapter.complete(request("hello")).await.unwrap_err();
        assert!(matches!(err, WebGateError::Upstream(_)));
        assert!(err.to_string().contains("usage limit"));
    }

    #[tokio::test]
    async fn complete_reports_unknown_on_exhausted_budget() {
        // Response never stabilizes and never signals completion.
        let backend = Arc::new(FakeBackend::new(
            (0..10)
                .map(|i| Some(format!("streaming chunk {i}")))
                .collect(),
        ));
        let config = WebChatConfig {
            max_polls: 3,
            ..test_config()
        };
        let adapter = GenericWebChatAdapter::new(config, backend);
        let err = adapter.complete(request("hello")).await.unwrap_err();
        assert!(matches!(err, WebGateError::CompletionUnknown(_)));
    }

    #[tokio::test]
    async fn complete_detects_stable_text() {
        let backend = Arc::new(FakeBackend::new(vec![
            Some("final answer".to_string()),
            Some("final answer".to_string()),
        ]));
        let adapter = GenericWebChatAdapter::new(test_config(), backend);
        let reply = adapter.complete(request("hello")).await.unwrap();
        assert_eq!(reply.text, "final answer");
    }

    #[tokio::test]
    async fn complete_requires_user_message() {
        let backend = Arc::new(FakeBackend::new(vec![]));
        let adapter = GenericWebChatAdapter::new(test_config(), backend);
        let req = ChatCompletionRequest {
            messages: vec![],
            ..request("ignored")
        };
        let err = adapter.complete(req).await.unwrap_err();
        assert!(matches!(err, WebGateError::InvalidRequest(_)));
    }

    #[tokio::test]
    async fn disabled_adapter_reports_not_configured() {
        let backend = Arc::new(FakeBackend::new(vec![]));
        let config = WebChatConfig {
            enabled: false,
            ..test_config()
        };
        let adapter = GenericWebChatAdapter::new(config, backend);
        let err = adapter.complete(request("hello")).await.unwrap_err();
        assert!(matches!(err, WebGateError::BackendNotConfigured(_)));
    }

    #[tokio::test]
    async fn correlation_marker_is_injected() {
        let backend = Arc::new(FakeBackend::new(vec![Some("ok [DONE]".to_string())]));
        let config = WebChatConfig {
            correlation_marker: Some("WG-CORRELATION-TOKEN".to_string()),
            ..test_config()
        };
        let adapter = GenericWebChatAdapter::new(config, backend.clone());
        adapter.complete(request("hello")).await.unwrap();
        assert!(
            backend
                .calls()
                .contains(&"fill:#prompt:hello\nWG-CORRELATION-TOKEN".to_string())
        );
    }

    #[test]
    fn last_user_text_handles_array_content() {
        let req = ChatCompletionRequest {
            messages: vec![
                ChatMessage {
                    role: "user".to_string(),
                    content: serde_json::json!([
                        {"type": "text", "text": "first"},
                        {"type": "text", "text": "second"}
                    ]),
                },
                ChatMessage {
                    role: "assistant".to_string(),
                    content: serde_json::json!("ignored"),
                },
            ],
            ..request("x")
        };
        assert_eq!(last_user_text(&req).as_deref(), Some("first\nsecond"));
    }
}
