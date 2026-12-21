use anyhow::Result;
use axum::serve;
use clap::{Parser, Subcommand};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;
use webgate_api::ApiConfig;
use webgate_browser::{
    AgentBrowserBackend, AgentBrowserConfig, AgentBrowserSupervisor, LightpandaConfig,
    LightpandaFetchAdapter, SystemProcessRunner, WebFetchBackend,
};
use webgate_connectors::{
    ConnectorRegistry, Crawl4AiClient, Crawl4AiConfig, GitHubConfig, GitHubConnector, RedditConfig,
    RedditConnector, ReqwestClient, RssConfig, RssConnector, XConfig, XConnector,
};
use webgate_core::policy::EgressPolicy;
use webgate_providers::{GenericWebChatAdapter, ProviderRegistry, builtin_presets};
use webgate_runtime::{JobStore, RuntimeLimits, Scheduler, WebGateRuntime};

#[derive(Debug, Parser)]
#[command(
    name = "webgate",
    version,
    about = "Self-hosted web AI gateway and research runtime"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the HTTP API service.
    Serve {
        #[arg(long, env = "WEBGATE_HOST", default_value = "127.0.0.1")]
        host: String,
        #[arg(long, env = "WEBGATE_PORT", default_value_t = 8787)]
        port: u16,
    },
    /// Run the MCP server over stdio.
    Mcp,
    /// Run the MCP server over HTTP.
    McpHttp {
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value = "8788")]
        port: u16,
    },
    /// Print a short diagnostic summary.
    Doctor,
}

// ---------------------------------------------------------------------------
// Configuration file (config/webgate.toml, override with WEBGATE_CONFIG).
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FileConfig {
    server: ServerConfig,
    logging: LoggingConfig,
    browser: BrowserFileConfig,
    crawl4ai: Crawl4AiFileConfig,
    connectors: ConnectorsFileConfig,
    providers: ProvidersFileConfig,
    image_provider: ImageProviderFileConfig,
    storage: StorageFileConfig,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct ServerConfig {
    host: String,
    port: u16,
    request_timeout_seconds: u64,
    max_request_bytes: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 8787,
            request_timeout_seconds: 180,
            max_request_bytes: 16 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LoggingConfig {
    level: String,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct BrowserFileConfig {
    automation_command: String,
    headless: bool,
    max_sessions: usize,
    operation_timeout_seconds: u64,
    /// Lightpanda retrieval backend for the `web` connector.
    lightpanda_command: String,
    lightpanda_enabled: bool,
}

impl Default for BrowserFileConfig {
    fn default() -> Self {
        Self {
            automation_command: "agent-browser".to_string(),
            headless: true,
            max_sessions: 4,
            operation_timeout_seconds: 120,
            lightpanda_command: "lightpanda".to_string(),
            lightpanda_enabled: false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct Crawl4AiFileConfig {
    enabled: bool,
    base_url: String,
}

impl Default for Crawl4AiFileConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: "http://127.0.0.1:11235".to_string(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ConnectorsFileConfig {
    enabled: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ProvidersFileConfig {
    enabled: Vec<String>,
    /// Per-provider selector/marker overrides keyed by provider ID.
    /// Applied on top of the built-in preset when the provider is enabled.
    #[serde(default)]
    overrides: HashMap<String, ProviderOverride>,
}

/// Per-provider overrides for web-chat adapter selectors and markers.
/// All fields are optional; unset fields retain the preset defaults.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ProviderOverride {
    input_selector: Option<String>,
    send_selector: Option<String>,
    response_selector: Option<String>,
    completion_markers: Option<Vec<String>>,
    quota_markers: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct ImageProviderFileConfig {
    enabled: bool,
    base_url: String,
    api_token: String,
    provider_id: String,
    display_name: String,
}

impl Default for ImageProviderFileConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            api_token: String::new(),
            provider_id: "openai-image".to_string(),
            display_name: "OpenAI-compatible image generation".to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct StorageFileConfig {
    artifact_root: String,
    artifact_retention_secs: u64,
    artifact_max_bytes: u64,
}

impl Default for StorageFileConfig {
    fn default() -> Self {
        Self {
            artifact_root: "./data/artifacts".to_string(),
            artifact_retention_secs: 7 * 24 * 60 * 60,
            artifact_max_bytes: 1024 * 1024 * 1024,
        }
    }
}

/// Load the config file, then apply environment overrides. Returns defaults
/// when no file is present.
fn load_config() -> FileConfig {
    let path =
        std::env::var("WEBGATE_CONFIG").unwrap_or_else(|_| "config/webgate.toml".to_string());
    let mut config = match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
            eprintln!("warning: failed to parse {path}: {e}; using defaults");
            FileConfig::default()
        }),
        Err(_) => FileConfig::default(),
    };
    apply_env_overrides(&mut config);
    config
}

/// Apply environment overrides on top of the config file. Environment
/// variables win so container deployments can configure WebGate without
/// mounting a config file. Unset variables leave the file value in place.
fn apply_env_overrides(config: &mut FileConfig) {
    if let Ok(level) = std::env::var("WEBGATE_LOG") {
        if !level.trim().is_empty() {
            config.logging.level = level;
        }
    }
    if let Ok(bin) = std::env::var("WEBGATE_AGENT_BROWSER_BIN") {
        if !bin.trim().is_empty() {
            config.browser.automation_command = bin;
        }
    }
    if let Ok(max) = std::env::var("WEBGATE_MAX_BROWSER") {
        if let Ok(n) = max.trim().parse::<usize>() {
            config.browser.max_sessions = n;
        }
    }
    if let Ok(bin) = std::env::var("WEBGATE_LIGHTPANDA_BIN") {
        if !bin.trim().is_empty() {
            config.browser.lightpanda_command = bin;
        }
    }
    if let Ok(value) = std::env::var("WEBGATE_LIGHTPANDA_ENABLED") {
        config.browser.lightpanda_enabled = matches!(
            value.trim().to_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        );
    }
    if let Ok(url) = std::env::var("WEBGATE_CRAWL4AI_URL") {
        if !url.trim().is_empty() {
            config.crawl4ai.base_url = url;
            config.crawl4ai.enabled = true;
        }
    }
    if let Ok(list) = std::env::var("WEBGATE_WEBCHAT_PROVIDERS") {
        let ids: Vec<String> = list
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if ids.iter().any(|id| id == "all") {
            config.providers.enabled = builtin_presets()
                .into_iter()
                .map(|p| p.provider_id)
                .collect();
        } else {
            config.providers.enabled = ids;
        }
    }
    for (var, id) in [
        ("WEBGATE_REDDIT_ENABLED", "reddit"),
        ("WEBGATE_RSS_ENABLED", "rss"),
    ] {
        if let Ok(value) = std::env::var(var) {
            let enabled = matches!(
                value.trim().to_lowercase().as_str(),
                "true" | "1" | "yes" | "on"
            );
            if enabled && !config.connectors.enabled.iter().any(|c| c == id) {
                config.connectors.enabled.push(id.to_string());
            } else if !enabled {
                config.connectors.enabled.retain(|c| c != id);
            }
        }
    }
    if let Ok(url) = std::env::var("WEBGATE_IMAGE_PROVIDER_URL") {
        if !url.trim().is_empty() {
            config.image_provider.base_url = url;
            config.image_provider.enabled = true;
        }
    }
    if let Ok(token) = std::env::var("WEBGATE_IMAGE_PROVIDER_TOKEN") {
        if !token.trim().is_empty() {
            config.image_provider.api_token = token;
        }
    }
}

// ---------------------------------------------------------------------------
// Runtime construction
// ---------------------------------------------------------------------------

/// Build the shared runtime from the config file and environment.
///
/// Provider presets and connectors are registered only when enabled in the
/// config; until then the registries are empty and chat/research return
/// provider-not-configured rather than fabricated results.
fn build_runtime(config: &FileConfig) -> WebGateRuntime {
    let providers = ProviderRegistry::new();
    let connectors = ConnectorRegistry::new();

    // Browser backend shared by all web-chat provider adapters.
    let supervisor = Arc::new(AgentBrowserSupervisor::new(
        AgentBrowserConfig {
            command: config.browser.automation_command.clone(),
            enabled: true,
            timeout: Duration::from_secs(config.browser.operation_timeout_seconds),
            ..Default::default()
        },
        Arc::new(SystemProcessRunner),
    ));
    let browser_backend: Arc<dyn webgate_browser::BrowserBackend> =
        Arc::new(AgentBrowserBackend::new(supervisor));

    // Register enabled provider presets, applying per-provider overrides.
    for mut preset in builtin_presets() {
        if config
            .providers
            .enabled
            .iter()
            .any(|id| id == &preset.provider_id)
        {
            preset.enabled = true;
            // Apply operator overrides for selectors and markers.
            if let Some(override_cfg) = config.providers.overrides.get(&preset.provider_id) {
                if let Some(sel) = &override_cfg.input_selector {
                    preset.input_selector = sel.clone();
                }
                if let Some(sel) = &override_cfg.send_selector {
                    preset.send_selector = sel.clone();
                }
                if let Some(sel) = &override_cfg.response_selector {
                    preset.response_selector = sel.clone();
                }
                if let Some(markers) = &override_cfg.completion_markers {
                    preset.completion_markers = markers.clone();
                }
                if let Some(markers) = &override_cfg.quota_markers {
                    preset.quota_markers = markers.clone();
                }
            }
            providers.register(Arc::new(GenericWebChatAdapter::new(
                preset,
                browser_backend.clone(),
            )));
        }
    }

    // Register OpenAI-compatible image generation provider if enabled.
    if config.image_provider.enabled && !config.image_provider.base_url.is_empty() {
        providers.register(Arc::new(
            webgate_providers::openai_image::OpenAiImageProvider::new(
                webgate_providers::openai_image::OpenAiImageConfig {
                    provider_id: config.image_provider.provider_id.clone(),
                    display_name: config.image_provider.display_name.clone(),
                    enabled: true,
                    base_url: config.image_provider.base_url.clone(),
                    api_token: if config.image_provider.api_token.is_empty() {
                        None
                    } else {
                        Some(config.image_provider.api_token.clone())
                    },
                    timeout: Duration::from_secs(60),
                },
            ),
        ));
    }

    // Register enabled connectors.
    let http = Arc::new(ReqwestClient::new());
    let enabled = &config.connectors.enabled;
    if enabled.iter().any(|id| id == "github") {
        connectors.register(Arc::new(GitHubConnector::new(
            GitHubConfig {
                enabled: true,
                token: std::env::var("WEBGATE_GITHUB_TOKEN")
                    .ok()
                    .filter(|t| !t.is_empty()),
                ..Default::default()
            },
            http.clone(),
        )));
    }
    if enabled.iter().any(|id| id == "rss") {
        connectors.register(Arc::new(RssConnector::new(
            RssConfig {
                enabled: true,
                ..Default::default()
            },
            http.clone(),
        )));
    }
    if enabled.iter().any(|id| id == "reddit") {
        connectors.register(Arc::new(RedditConnector::new(
            RedditConfig {
                enabled: true,
                ..Default::default()
            },
            http.clone(),
        )));
    }
    if enabled.iter().any(|id| id == "x") {
        connectors.register(Arc::new(XConnector::new(
            XConfig {
                enabled: true,
                bearer_token: std::env::var("WEBGATE_X_BEARER_TOKEN")
                    .ok()
                    .filter(|t| !t.is_empty()),
                ..Default::default()
            },
            http.clone(),
        )));
    }

    // Lightpanda web retrieval backend (optional, capability-gated).
    let web_fetch: Option<Arc<dyn WebFetchBackend>> = if config.browser.lightpanda_enabled {
        Some(Arc::new(LightpandaFetchAdapter::new(
            LightpandaConfig {
                command: config.browser.lightpanda_command.clone(),
                enabled: true,
                timeout: Duration::from_secs(config.browser.operation_timeout_seconds),
                ..Default::default()
            },
            Arc::new(SystemProcessRunner),
        )))
    } else {
        None
    };

    // Crawl4AI sidecar (optional).
    let crawl4ai = if config.crawl4ai.enabled {
        Some(Arc::new(Crawl4AiClient::new(
            Crawl4AiConfig {
                enabled: true,
                base_url: config.crawl4ai.base_url.clone(),
                token: std::env::var("WEBGATE_CRAWL4AI_TOKEN")
                    .ok()
                    .filter(|t| !t.is_empty()),
                timeout: Duration::from_secs(config.server.request_timeout_seconds),
            },
            http,
        )))
    } else {
        None
    };

    let budgets = webgate_runtime::WorkloadBudgets {
        chat: (
            env_usize("WEBGATE_BUDGET_CHAT_MIN", 2),
            env_usize("WEBGATE_MAX_CHAT", 8),
        ),
        research: (
            env_usize("WEBGATE_BUDGET_RESEARCH_MIN", 2),
            env_usize("WEBGATE_MAX_RESEARCH", 8),
        ),
        browser: (
            env_usize("WEBGATE_BUDGET_BROWSER_MIN", 1),
            config.browser.max_sessions,
        ),
    };
    let scheduler = Scheduler::new(
        RuntimeLimits::from_budgets(&budgets),
        Duration::from_secs(config.server.request_timeout_seconds),
    );

    let jobs = match std::env::var("WEBGATE_JOBS_PATH") {
        Ok(path) if !path.is_empty() => JobStore::new_with_path(PathBuf::from(path)),
        _ => JobStore::default(),
    };
    let artifacts = webgate_runtime::ArtifactStore::with_retention(
        PathBuf::from(&config.storage.artifact_root),
        Duration::from_secs(config.storage.artifact_retention_secs),
        config.storage.artifact_max_bytes,
    );
    let cache_ttl = std::env::var("WEBGATE_CACHE_TTL_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    let cache = webgate_runtime::TtlCache::new(
        Duration::from_secs(cache_ttl),
        std::env::var("WEBGATE_CACHE_MAX_ENTRIES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(256),
    );
    WebGateRuntime::new_with_job_store(providers, connectors, scheduler, crawl4ai, jobs)
        .with_artifacts(artifacts)
        .with_cache(cache)
        .with_web_fetch(web_fetch)
}

fn api_config(config: &FileConfig) -> ApiConfig {
    let token_scopes = std::env::var("WEBGATE_API_TOKEN_SCOPES")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.split(',')
                .filter_map(|scope| match scope.trim() {
                    "read" => Some(webgate_api::Scope::Read),
                    "write" => Some(webgate_api::Scope::Write),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    ApiConfig {
        auth_token: std::env::var("WEBGATE_API_TOKEN")
            .ok()
            .filter(|t| !t.is_empty()),
        token_scopes,
        egress: EgressPolicy::default(),
        max_request_bytes: config.server.max_request_bytes,
        max_artifact_bytes: config.storage.artifact_max_bytes,
    }
}

fn mcp_config() -> webgate_mcp::McpConfig {
    webgate_mcp::McpConfig {
        allow_provider_submission: std::env::var("WEBGATE_MCP_ALLOW_SUBMISSION")
            .ok()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
        egress: EgressPolicy::default(),
    }
}

/// Print a configuration diagnostic. Never prints secret values.
fn doctor() {
    use webgate_core::audit::{redact_secret, redact_url};

    let config = load_config();
    let runtime = build_runtime(&config);
    let providers = runtime.providers().list();
    let enabled = providers.iter().filter(|d| d.enabled).count();
    println!("WebGate doctor");
    println!(
        "  providers: {} registered, {} enabled",
        providers.len(),
        enabled
    );
    println!(
        "  connectors: {} registered",
        runtime.connectors().list().len()
    );

    match std::env::var("WEBGATE_API_TOKEN") {
        Ok(token) if !token.is_empty() => {
            println!("  api auth: enabled (token {})", redact_secret(&token))
        }
        _ => {
            println!("  api auth: DISABLED - set WEBGATE_API_TOKEN before exposing beyond loopback")
        }
    }
    match std::env::var("WEBGATE_MCP_TOKEN") {
        Ok(token) if !token.is_empty() => {
            println!("  mcp-http auth: enabled (token {})", redact_secret(&token))
        }
        _ => println!("  mcp-http auth: DISABLED - set WEBGATE_MCP_TOKEN for non-loopback use"),
    }
    if config.crawl4ai.enabled {
        println!(
            "  crawl4ai sidecar: {} (token {})",
            redact_url(&config.crawl4ai.base_url),
            redact_secret(&std::env::var("WEBGATE_CRAWL4AI_TOKEN").unwrap_or_default()),
        );
    } else {
        println!("  crawl4ai sidecar: disabled (set [crawl4ai] enabled = true to enable)");
    }
    if config.browser.lightpanda_enabled {
        println!(
            "  lightpanda retrieval: {} (web connector enabled)",
            redact_url(&config.browser.lightpanda_command)
        );
    } else {
        println!(
            "  lightpanda retrieval: disabled (set [browser] lightpanda_enabled = true to enable)"
        );
    }
    if config.image_provider.enabled && !config.image_provider.base_url.is_empty() {
        println!(
            "  image generation: {} ({})",
            redact_url(&config.image_provider.base_url),
            config.image_provider.provider_id
        );
    } else {
        println!(
            "  image generation: disabled (set [image_provider] enabled = true and base_url to enable)"
        );
    }
    println!("  egress policy: default (loopback, private, link-local, and metadata IPs blocked)");
}

#[tokio::main]
async fn main() -> Result<()> {
    let config = load_config();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(&config.logging.level)),
        )
        .init();

    match Args::parse().command {
        Command::Serve { host, port } => {
            let runtime = build_runtime(&config);
            let config = api_config(&config);
            let address = format!("{host}:{port}");
            let listener = TcpListener::bind(&address).await?;
            tracing::info!(%address, auth = config.auth_token.is_some(), "WebGate API listening");
            serve(listener, webgate_api::router(runtime, config)).await?;
        }
        Command::Mcp => {
            let runtime = build_runtime(&config);
            let config = mcp_config();
            let server = webgate_mcp::McpServer::new(runtime, config);
            webgate_mcp::run_stdio(server).await?;
        }
        Command::McpHttp { host, port } => {
            let runtime = build_runtime(&config);
            let config = mcp_config();
            let server = webgate_mcp::McpServer::new(runtime, config);
            let addr = format!("{host}:{port}")
                .parse()
                .map_err(|e| anyhow::anyhow!("invalid address: {e}"))?;
            let auth_token = std::env::var("WEBGATE_MCP_TOKEN")
                .ok()
                .filter(|t| !t.is_empty());
            webgate_mcp::run_http(server, addr, auth_token).await?;
        }
        Command::Doctor => doctor(),
    }

    Ok(())
}

/// Parse an environment variable as a usize, falling back to a default.
fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_override_applies_to_preset() {
        let mut config = FileConfig::default();
        config.providers.enabled = vec!["chatgpt".to_string()];
        config.providers.overrides.insert(
            "chatgpt".to_string(),
            ProviderOverride {
                input_selector: Some("#custom-input".to_string()),
                send_selector: Some("#custom-send".to_string()),
                ..Default::default()
            },
        );

        // Simulate the registration loop logic.
        let mut preset = builtin_presets()
            .into_iter()
            .find(|p| p.provider_id == "chatgpt")
            .expect("chatgpt preset exists");
        preset.enabled = true;
        if let Some(override_cfg) = config.providers.overrides.get(&preset.provider_id) {
            if let Some(sel) = &override_cfg.input_selector {
                preset.input_selector = sel.clone();
            }
            if let Some(sel) = &override_cfg.send_selector {
                preset.send_selector = sel.clone();
            }
        }

        assert_eq!(preset.input_selector, "#custom-input");
        assert_eq!(preset.send_selector, "#custom-send");
        // Unset fields retain defaults.
        assert!(
            preset
                .response_selector
                .contains("data-message-author-role")
        );
    }

    #[test]
    fn provider_override_absent_retains_defaults() {
        let preset = builtin_presets()
            .into_iter()
            .find(|p| p.provider_id == "chatgpt")
            .expect("chatgpt preset exists");

        // No override configured; preset retains built-in selectors.
        assert!(preset.input_selector.contains("textarea"));
        assert!(preset.send_selector.contains("submit"));
    }
}
