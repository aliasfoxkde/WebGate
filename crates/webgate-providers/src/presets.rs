//! Built-in web-chat provider presets.
//!
//! Each preset is a [`WebChatConfig`] for a browser-backed provider. Selectors
//! and markers are operator-tunable defaults: web-chat UIs change frequently,
//! so deployments should verify and override them via configuration. These are
//! starting points, not guaranteed-stable contracts.

use std::time::Duration;

use crate::webchat::WebChatConfig;

fn base(provider_id: &str, display_name: &str, chat_url: &str) -> WebChatConfig {
    WebChatConfig {
        provider_id: provider_id.to_string(),
        display_name: display_name.to_string(),
        // Presets ship disabled; operators enable the providers they authorize.
        enabled: false,
        chat_url: chat_url.to_string(),
        input_selector: "textarea, [contenteditable='true'], [role='textbox']".to_string(),
        send_selector: "button[type='submit'], [aria-label='Send message']".to_string(),
        response_selector: "[data-message-author-role='assistant'], .response".to_string(),
        completion_markers: vec![],
        quota_markers: vec![
            "usage limit".to_string(),
            "you've reached your".to_string(),
            "try again later".to_string(),
        ],
        correlation_marker: None,
        response_timeout: Duration::from_secs(60),
        poll_interval: Duration::from_millis(500),
        max_polls: 120,
    }
}

/// Return the built-in provider presets. All ship disabled.
pub fn builtin_presets() -> Vec<WebChatConfig> {
    vec![
        base("chatgpt", "ChatGPT (web)", "https://chatgpt.com/"),
        base("gemini", "Gemini (web)", "https://gemini.google.com/app"),
        base("claude", "Claude (web)", "https://claude.ai/new"),
        base(
            "perplexity",
            "Perplexity (web)",
            "https://www.perplexity.ai/",
        ),
        base("deepseek", "DeepSeek (web)", "https://chat.deepseek.com/"),
        base("grok", "Grok (web)", "https://grok.com/"),
        base("kimi", "Kimi (web)", "https://kimi.moonshot.cn/"),
        base("glm", "GLM (web)", "https://chatglm.cn/"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_ship_disabled_and_unique() {
        let presets = builtin_presets();
        assert!(!presets.is_empty());
        let mut ids: Vec<_> = presets.iter().map(|p| p.provider_id.clone()).collect();
        ids.sort();
        let unique_len = {
            let mut dedup = ids.clone();
            dedup.dedup();
            dedup.len()
        };
        assert_eq!(ids.len(), unique_len, "preset ids must be unique");
        for preset in &presets {
            assert!(!preset.enabled, "presets must ship disabled");
            assert!(preset.chat_url.starts_with("https://"));
            assert!(!preset.quota_markers.is_empty());
        }
    }
}
