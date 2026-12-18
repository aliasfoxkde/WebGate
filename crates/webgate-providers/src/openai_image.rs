//! OpenAI-compatible image generation provider.
//!
//! This provider calls an OpenAI-compatible image generation API (such as
//! OpenAI's DALL-E, a local Stable Diffusion server, or any service that
//! exposes the same interface). The provider is configured with a base URL
//! and optional API token.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use webgate_core::{ImageGenerationRequest, WebGateError};

use crate::{ProviderAdapter, ProviderCapabilities, ProviderDescriptor, ProviderReply};

/// Configuration for the OpenAI-compatible image generation provider.
#[derive(Clone, Debug)]
pub struct OpenAiImageConfig {
    pub provider_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub base_url: String,
    pub api_token: Option<String>,
    pub timeout: std::time::Duration,
}

/// OpenAI-compatible image generation provider.
#[derive(Clone)]
pub struct OpenAiImageProvider {
    config: OpenAiImageConfig,
    client: reqwest::Client,
}

impl OpenAiImageProvider {
    pub fn new(config: OpenAiImageConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(config.timeout)
            .build()
            .expect("failed to build HTTP client");
        Self { config, client }
    }
}

#[derive(Serialize)]
struct ImageRequest {
    model: String,
    prompt: String,
    n: u32,
    size: String,
    response_format: String,
}

#[derive(Deserialize)]
struct ImageResponse {
    data: Vec<ImageData>,
}

#[derive(Deserialize)]
struct ImageData {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    b64_json: Option<String>,
}

#[async_trait]
impl ProviderAdapter for OpenAiImageProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: self.config.provider_id.clone(),
            display_name: self.config.display_name.clone(),
            enabled: self.config.enabled,
            capabilities: ProviderCapabilities {
                chat: false,
                streaming: false,
                image_generation: true,
                reference_images: false,
                file_upload: false,
                conversation_resume: false,
                usage_reporting: false,
            },
        }
    }

    async fn complete(
        &self,
        _request: webgate_core::ChatCompletionRequest,
    ) -> Result<ProviderReply, WebGateError> {
        Err(WebGateError::UnsupportedCapability("chat".to_string()))
    }

    async fn generate_image(
        &self,
        request: ImageGenerationRequest,
    ) -> Result<Vec<u8>, WebGateError> {
        if !self.config.enabled {
            return Err(WebGateError::BackendNotConfigured(
                "image generation provider is disabled".to_string(),
            ));
        }

        let url = format!(
            "{}/v1/images/generations",
            self.config.base_url.trim_end_matches('/')
        );
        let n = request.n.unwrap_or(1);
        let size = request.size.unwrap_or_else(|| "1024x1024".to_string());

        let body = ImageRequest {
            model: request.model.clone(),
            prompt: request.prompt,
            n,
            size,
            response_format: "b64_json".to_string(),
        };

        let mut req = self.client.post(&url).json(&body);
        if let Some(token) = &self.config.api_token {
            req = req.bearer_auth(token);
        }

        let response = req
            .send()
            .await
            .map_err(|e| WebGateError::Upstream(format!("image generation request failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            return Err(WebGateError::Upstream(format!(
                "image generation API returned {status}: {text}"
            )));
        }

        let image_response: ImageResponse = response
            .json()
            .await
            .map_err(|e| WebGateError::Upstream(format!("failed to parse image response: {e}")))?;

        if image_response.data.is_empty() {
            return Err(WebGateError::Upstream(
                "image generation API returned no images".to_string(),
            ));
        }

        // Return the first image. For n > 1, the caller should make multiple requests.
        let data = &image_response.data[0];
        if let Some(b64) = &data.b64_json {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| WebGateError::Upstream(format!("failed to decode base64 image: {e}")))
        } else if let Some(url) = &data.url {
            // Fetch the image from the URL.
            let bytes = self
                .client
                .get(url)
                .send()
                .await
                .map_err(|e| WebGateError::Upstream(format!("failed to fetch image: {e}")))?
                .bytes()
                .await
                .map_err(|e| WebGateError::Upstream(format!("failed to read image bytes: {e}")))?;
            Ok(bytes.to_vec())
        } else {
            Err(WebGateError::Upstream(
                "image generation API returned no image data".to_string(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_has_image_generation_capability() {
        let provider = OpenAiImageProvider::new(OpenAiImageConfig {
            provider_id: "test".to_string(),
            display_name: "Test".to_string(),
            enabled: true,
            base_url: "http://localhost:8080".to_string(),
            api_token: None,
            timeout: std::time::Duration::from_secs(30),
        });
        let desc = provider.descriptor();
        assert!(desc.capabilities.image_generation);
        assert!(!desc.capabilities.chat);
    }

    #[tokio::test]
    async fn disabled_provider_returns_not_configured() {
        let provider = OpenAiImageProvider::new(OpenAiImageConfig {
            provider_id: "test".to_string(),
            display_name: "Test".to_string(),
            enabled: false,
            base_url: "http://localhost:8080".to_string(),
            api_token: None,
            timeout: std::time::Duration::from_secs(30),
        });
        let request = ImageGenerationRequest {
            model: "test".to_string(),
            prompt: "test".to_string(),
            n: None,
            size: None,
        };
        let result = provider.generate_image(request).await;
        assert!(matches!(result, Err(WebGateError::BackendNotConfigured(_))));
    }
}
