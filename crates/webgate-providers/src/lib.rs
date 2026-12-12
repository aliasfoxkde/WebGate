//! Web-chat and model-provider contracts. Provider semantics stay separate
//! from browser-engine transport details.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use webgate_core::{ChatCompletionRequest, WebGateError};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub chat: bool,
    pub streaming: bool,
    pub image_generation: bool,
    pub reference_images: bool,
    pub file_upload: bool,
    pub conversation_resume: bool,
    pub usage_reporting: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderDescriptor {
    pub id: String,
    pub display_name: String,
    pub enabled: bool,
    pub capabilities: ProviderCapabilities,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderReply {
    pub text: String,
    pub conversation_id: Option<String>,
    pub upstream_message_id: Option<String>,
    pub usage: Option<serde_json::Value>,
}

#[async_trait]
pub trait ProviderAdapter: Send + Sync {
    fn descriptor(&self) -> ProviderDescriptor;
    async fn complete(&self, request: ChatCompletionRequest)
    -> Result<ProviderReply, WebGateError>;
}

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;

/// Registry of enabled provider adapters keyed by provider id.
#[derive(Clone, Default)]
pub struct ProviderRegistry {
    adapters: Arc<RwLock<HashMap<String, Arc<dyn ProviderAdapter>>>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, adapter: Arc<dyn ProviderAdapter>) {
        let descriptor = adapter.descriptor();
        if !descriptor.enabled {
            return;
        }
        self.adapters.write().insert(descriptor.id.clone(), adapter);
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn ProviderAdapter>> {
        self.adapters.read().get(id).cloned()
    }

    pub fn list(&self) -> Vec<ProviderDescriptor> {
        self.adapters
            .read()
            .values()
            .map(|a| a.descriptor())
            .collect()
    }

    pub fn find_for_model(&self, model: &str) -> Option<Arc<dyn ProviderAdapter>> {
        // Simple convention: provider id is the model prefix before the first colon.
        let provider_id = model.split(':').next().unwrap_or(model);
        self.get(provider_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use webgate_core::{ChatCompletionRequest, WebGateError};

    struct FakeProvider {
        id: String,
        enabled: bool,
    }

    #[async_trait]
    impl ProviderAdapter for FakeProvider {
        fn descriptor(&self) -> ProviderDescriptor {
            ProviderDescriptor {
                id: self.id.clone(),
                display_name: self.id.clone(),
                enabled: self.enabled,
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
            _request: ChatCompletionRequest,
        ) -> Result<ProviderReply, WebGateError> {
            Ok(ProviderReply {
                text: format!("reply from {}", self.id),
                conversation_id: None,
                upstream_message_id: None,
                usage: None,
            })
        }
    }

    #[test]
    fn registry_registers_enabled_only() {
        let registry = ProviderRegistry::new();
        registry.register(Arc::new(FakeProvider {
            id: "enabled".to_string(),
            enabled: true,
        }));
        registry.register(Arc::new(FakeProvider {
            id: "disabled".to_string(),
            enabled: false,
        }));
        assert!(registry.get("enabled").is_some());
        assert!(registry.get("disabled").is_none());
        assert_eq!(registry.list().len(), 1);
    }

    #[test]
    fn registry_finds_provider_for_model() {
        let registry = ProviderRegistry::new();
        registry.register(Arc::new(FakeProvider {
            id: "openai".to_string(),
            enabled: true,
        }));
        assert!(registry.find_for_model("openai:gpt-4").is_some());
        assert!(registry.find_for_model("unknown:model").is_none());
    }
}

use webgate_browser::{AgentBrowserSupervisor, BrowserSessionRequest};

/// Generic web-chat adapter using agent-browser supervisor.
pub struct GenericWebChatAdapter {
    supervisor: AgentBrowserSupervisor,
    provider_id: String,
    display_name: String,
}

impl GenericWebChatAdapter {
    pub fn new(
        supervisor: AgentBrowserSupervisor,
        provider_id: String,
        display_name: String,
    ) -> Self {
        Self {
            supervisor,
            provider_id,
            display_name,
        }
    }
}

#[async_trait]
impl ProviderAdapter for GenericWebChatAdapter {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: self.provider_id.clone(),
            display_name: self.display_name.clone(),
            enabled: true,
            capabilities: ProviderCapabilities {
                chat: true,
                streaming: false,
                image_generation: false,
                reference_images: false,
                file_upload: false,
                conversation_resume: true,
                usage_reporting: false,
            },
        }
    }

    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ProviderReply, WebGateError> {
        // Create a session for this conversation
        let session_id = format!("chat-{}", uuid::Uuid::new_v4());
        let session_request = BrowserSessionRequest {
            session_id: session_id.clone(),
            profile_key: None,
            headless: true,
        };

        self.supervisor.create_session(session_request).await?;

        // Navigate to the chat interface (placeholder URL)
        // In a real implementation, this would be provider-specific
        self.supervisor
            .navigate(&session_id, "https://chat.example.com")
            .await?;

        // Extract the last user message
        let last_message = request
            .messages
            .last()
            .ok_or_else(|| WebGateError::InvalidRequest("no messages provided".to_string()))?;

        // Submit the message (placeholder implementation)
        // In a real implementation, this would interact with the web UI
        let response_text = format!("Echo: {}", last_message.content);

        // Close the session
        self.supervisor.close_session(&session_id).await?;

        Ok(ProviderReply {
            text: response_text,
            conversation_id: Some(session_id),
            upstream_message_id: None,
            usage: None,
        })
    }
}

#[cfg(test)]
mod web_chat_tests {
    use super::*;
    use std::path::PathBuf;
    use webgate_browser::SupervisorConfig;

    #[test]
    fn generic_adapter_descriptor() {
        let config = SupervisorConfig {
            binary_path: Some(PathBuf::from("/nonexistent/agent-browser")),
            timeout: std::time::Duration::from_secs(5),
            max_output_bytes: 1024,
        };
        let supervisor = AgentBrowserSupervisor::new(config);
        let adapter = GenericWebChatAdapter::new(
            supervisor,
            "test-provider".to_string(),
            "Test Provider".to_string(),
        );

        let descriptor = adapter.descriptor();
        assert_eq!(descriptor.id, "test-provider");
        assert_eq!(descriptor.display_name, "Test Provider");
        assert!(descriptor.enabled);
        assert!(descriptor.capabilities.chat);
        assert!(descriptor.capabilities.conversation_resume);
    }
}
