//! Web-chat and model-provider contracts. Provider semantics stay separate
//! from browser-engine transport details.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use webgate_core::{
    ChatCompletionChunk, ChatCompletionRequest, ImageGenerationRequest, WebGateError,
};

pub mod openai_image;
pub mod presets;
pub mod webchat;

pub use presets::builtin_presets;
pub use webchat::{GenericWebChatAdapter, WebChatConfig};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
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
    /// Stream the completion as OpenAI-compatible chunks. The default
    /// implementation runs `complete` and emits the full text as a single
    /// chunk; providers with true token streaming override this.
    async fn stream(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<Vec<ChatCompletionChunk>, WebGateError> {
        let model = request.model.clone();
        let reply = self.complete(request).await?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let id = format!("chatcmpl-{}-{}", self.descriptor().id, nanos);
        Ok(vec![ChatCompletionChunk::delta(
            &id,
            &model,
            Some("assistant"),
            Some(&reply.text),
            Some("stop"),
        )])
    }
    /// Generate image bytes for a prompt. The default implementation reports
    /// the capability as unsupported; providers that declare
    /// `image_generation` override this.
    async fn generate_image(
        &self,
        _request: ImageGenerationRequest,
    ) -> Result<Vec<u8>, WebGateError> {
        Err(WebGateError::UnsupportedCapability(
            "image generation".to_string(),
        ))
    }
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
