use anyhow::Result;
use axum::serve;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;
use webgate_api::ApiConfig;
use webgate_browser::{
    AgentBrowserBackend, AgentBrowserConfig, AgentBrowserSupervisor, SystemProcessRunner,
};
use webgate_connectors::{
    ConnectorRegistry, Crawl4AiClient, Crawl4AiConfig, GitHubConfig, GitHubConnector, RedditConfig,
    RedditConnector, ReqwestClient, RssConfig, RssConnector, XConfig, XConnector,
};
use webgate_core::policy::EgressPolicy;
use webgate_providers::{GenericWebChatAdapter, ProviderRegistry, WebChatConfig, builtin_presets};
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

/// Build the shared runtime. Connectors and providers are registered from
/// environment variables; unconfigured capabilities report not-configured
/// rather than fabricated results.
fn build_runtime() -> WebGateRuntime {
    let providers = ProviderRegistry::new();
    let connectors = ConnectorRegistry::new();
    let scheduler = Scheduler::new(
        RuntimeLimits::new(
            env_usize("WEBGATE_MAX_CHAT", 8),
            env_usize("WEBGATE_MAX_RESEARCH", 8),
            env_usize("WEBGATE_MAX_BROWSER", 4),
        ),
        Duration::from_secs(120),
    );

    let http = Arc::new(ReqwestClient::new());

    // --- Connectors ---
    if let Ok(token) = std::env::var("WEBGATE_GITHUB_TOKEN") {
        if !token.is_empty() {
            let config = GitHubConfig {
                enabled: true,
                token: Some(token),
                ..Default::default()
            };
            connectors.register(Arc::new(GitHubConnector::new(config, http.clone())));
        }
    }

    if env_bool("WEBGATE_REDDIT_ENABLED") {
        let config = RedditConfig {
            enabled: true,
            ..Default::default()
        };
        connectors.register(Arc::new(RedditConnector::new(config, http.clone())));
    }

    if let Ok(token) = std::env::var("WEBGATE_X_BEARER_TOKEN") {
        if !token.is_empty() {
            let config = XConfig {
                enabled: true,
                bearer_token: Some(token),
                ..Default::default()
            };
            connectors.register(Arc::new(XConnector::new(config, http.clone())));
        }
    }

    if env_bool("WEBGATE_RSS_ENABLED") {
        let config = RssConfig {
            enabled: true,
            ..Default::default()
        };
        connectors.register(Arc::new(RssConnector::new(config, http.clone())));
    }

    // --- Crawl4AI sidecar ---
    let crawl4ai = std::env::var("WEBGATE_CRAWL4AI_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .map(|url| {
            let config = Crawl4AiConfig {
                enabled: true,
                base_url: url,
                token: std::env::var("WEBGATE_CRAWL4AI_TOKEN")
                    .ok()
                    .filter(|t| !t.is_empty()),
                ..Default::default()
            };
            Arc::new(Crawl4AiClient::new(config, http.clone()))
        });

    // --- Web-chat providers ---
    let webchat_enabled = std::env::var("WEBGATE_WEBCHAT_PROVIDERS").unwrap_or_default();
    if !webchat_enabled.is_empty() {
        let backend = build_browser_backend();
        if let Some(backend) = backend {
            let presets = builtin_presets();
            let enabled_ids: Vec<String> = if webchat_enabled == "all" {
                presets.iter().map(|p| p.provider_id.clone()).collect()
            } else {
                webchat_enabled
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            for mut preset in presets {
                if enabled_ids.contains(&preset.provider_id) {
                    preset.enabled = true;
                    let adapter = GenericWebChatAdapter::new(preset, backend.clone());
                    providers.register(Arc::new(adapter));
                }
            }
        }
    }

    let jobs = match std::env::var("WEBGATE_JOBS_PATH") {
        Ok(path) if !path.is_empty() => JobStore::new_with_path(PathBuf::from(path)),
        _ => JobStore::default(),
    };
    WebGateRuntime::new_with_job_store(providers, connectors, scheduler, crawl4ai, jobs)
}

fn build_browser_backend() -> Option<Arc<dyn webgate_browser::BrowserBackend>> {
    let command = std::env::var("WEBGATE_AGENT_BROWSER_BIN")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "agent-browser".to_string());

    let config = AgentBrowserConfig {
        command,
        enabled: true,
        timeout: Duration::from_secs(30),
        max_output_bytes: 1 << 20,
        profile_dir: std::env::var("WEBGATE_AGENT_BROWSER_PROFILE")
            .ok()
            .filter(|s| !s.is_empty()),
    };

    let supervisor = Arc::new(AgentBrowserSupervisor::new(
        config,
        Arc::new(SystemProcessRunner),
    ));
    Some(Arc::new(AgentBrowserBackend::new(supervisor)))
}

fn api_config() -> ApiConfig {
    ApiConfig {
        auth_token: std::env::var("WEBGATE_API_TOKEN")
            .ok()
            .filter(|t| !t.is_empty()),
        egress: EgressPolicy::default(),
    }
}

fn mcp_config() -> webgate_mcp::McpConfig {
    webgate_mcp::McpConfig {
        allow_provider_submission: env_bool("WEBGATE_MCP_ALLOW_SUBMISSION"),
        egress: EgressPolicy::default(),
    }
}

/// Print a configuration diagnostic. Never prints secret values.
fn doctor() {
    use webgate_core::audit::{redact_secret, redact_url};

    let runtime = build_runtime();
    let providers = runtime.providers().list();
    let enabled = providers.iter().filter(|d| d.enabled).count();
    println!("WebGate doctor");
    println!(
        "  providers: {} registered, {} enabled",
        providers.len(),
        enabled
    );
    for p in &providers {
        println!("    - {} ({})", p.id, p.display_name);
    }

    let connectors = runtime.connectors().list();
    println!("  connectors: {} registered", connectors.len());
    for c in &connectors {
        println!(
            "    - {} (search={}, fetch={}, crawl={})",
            c.id, c.supports_search, c.supports_fetch, c.supports_crawl
        );
    }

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
    match std::env::var("WEBGATE_CRAWL4AI_URL") {
        Ok(url) if !url.is_empty() => println!(
            "  crawl4ai sidecar: {} (token {})",
            redact_url(&url),
            redact_secret(&std::env::var("WEBGATE_CRAWL4AI_TOKEN").unwrap_or_default()),
        ),
        _ => println!("  crawl4ai sidecar: disabled (set WEBGATE_CRAWL4AI_URL to enable)"),
    }

    match std::env::var("WEBGATE_AGENT_BROWSER_BIN") {
        Ok(bin) if !bin.is_empty() => {
            println!(
                "  agent-browser: {} (webchat providers: {})",
                bin,
                std::env::var("WEBGATE_WEBCHAT_PROVIDERS").unwrap_or_default()
            );
        }
        _ => println!("  agent-browser: not configured (set WEBGATE_AGENT_BROWSER_BIN)"),
    }

    println!("  egress policy: default (loopback, private, link-local, and metadata IPs blocked)");
}

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn env_bool(key: &str) -> bool {
    std::env::var(key)
        .ok()
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    match Args::parse().command {
        Command::Serve { host, port } => {
            let runtime = build_runtime();
            let config = api_config();
            let address = format!("{host}:{port}");
            let listener = TcpListener::bind(&address).await?;
            tracing::info!(%address, auth = config.auth_token.is_some(), "WebGate API listening");
            serve(listener, webgate_api::router(runtime, config)).await?;
        }
        Command::Mcp => {
            let runtime = build_runtime();
            let config = mcp_config();
            let server = webgate_mcp::McpServer::new(runtime, config);
            webgate_mcp::run_stdio(server).await?;
        }
        Command::McpHttp { host, port } => {
            let runtime = build_runtime();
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
