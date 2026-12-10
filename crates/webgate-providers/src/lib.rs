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
    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ProviderReply, WebGateError>;
}
