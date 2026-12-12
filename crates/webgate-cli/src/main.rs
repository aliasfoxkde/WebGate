use anyhow::Result;
use axum::serve;
use clap::{Parser, Subcommand};
use std::time::Duration;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;
use webgate_api::ApiConfig;
use webgate_connectors::ConnectorRegistry;
use webgate_core::policy::EgressPolicy;
use webgate_providers::ProviderRegistry;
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

/// Build the shared runtime. Provider and connector adapters are registered as
/// they are configured; until then the registries are empty and chat/research
/// return provider-not-configured rather than fabricated results.
fn build_runtime() -> Result<WebGateRuntime> {
    let providers = ProviderRegistry::new();
    let connectors = ConnectorRegistry::new();
    let scheduler = Scheduler::new(
        RuntimeLimits::new(
            std::env::var("WEBGATE_MAX_CHAT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(8),
            std::env::var("WEBGATE_MAX_RESEARCH")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(8),
            std::env::var("WEBGATE_MAX_BROWSER")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
        ),
        Duration::from_secs(120),
    );
    let runtime = WebGateRuntime::new(providers, connectors, scheduler, None);
    let runtime = match std::env::var("WEBGATE_JOB_DIR") {
        Ok(dir) if !dir.trim().is_empty() => {
            let store = JobStore::open(dir.trim())
                .map_err(|e| anyhow::anyhow!("job store {}: {e}", dir.trim()))?;
            runtime.with_job_store(store)
        }
        _ => runtime,
    };
    Ok(runtime)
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
        allow_provider_submission: std::env::var("WEBGATE_MCP_ALLOW_SUBMISSION")
            .ok()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
        egress: EgressPolicy::default(),
    }
}

/// True when `host` is a loopback literal or `localhost`. Only loopback may
/// run without an API token; anything else must be authenticated.
fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Print a configuration diagnostic. Never prints secret values.
fn doctor() -> Result<()> {
    use webgate_core::audit::{redact_secret, redact_url};

    let runtime = build_runtime()?;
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
    match std::env::var("WEBGATE_CRAWL4AI_URL") {
        Ok(url) if !url.is_empty() => println!(
            "  crawl4ai sidecar: {} (token {})",
            redact_url(&url),
            redact_secret(&std::env::var("WEBGATE_CRAWL4AI_TOKEN").unwrap_or_default()),
        ),
        _ => println!("  crawl4ai sidecar: disabled (set WEBGATE_CRAWL4AI_URL to enable)"),
    }
    println!("  egress policy: default (loopback, private, link-local, and metadata IPs blocked)");
    Ok(())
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
            let runtime = build_runtime()?;
            let config = api_config();
            if !is_loopback_host(&host) && config.auth_token.is_none() {
                anyhow::bail!(
                    "refusing to bind {host}:{port} without WEBGATE_API_TOKEN; \
                     set a token or bind 127.0.0.1"
                );
            }
            let address = format!("{host}:{port}");
            let listener = TcpListener::bind(&address).await?;
            tracing::info!(%address, auth = config.auth_token.is_some(), "WebGate API listening");
            serve(listener, webgate_api::router(runtime, config)).await?;
        }
        Command::Mcp => {
            let runtime = build_runtime()?;
            let config = mcp_config();
            let server = webgate_mcp::McpServer::new(runtime, config);
            webgate_mcp::run_stdio(server).await?;
        }
        Command::McpHttp { host, port } => {
            let runtime = build_runtime()?;
            let config = mcp_config();
            let server = webgate_mcp::McpServer::new(runtime, config);
            let addr = format!("{host}:{port}")
                .parse()
                .map_err(|e| anyhow::anyhow!("invalid address: {e}"))?;
            let auth_token = std::env::var("WEBGATE_MCP_TOKEN")
                .ok()
                .filter(|t| !t.is_empty());
            if !is_loopback_host(&host) && auth_token.is_none() {
                anyhow::bail!(
                    "refusing to bind {host}:{port} without WEBGATE_MCP_TOKEN; \
                     set a token or bind 127.0.0.1"
                );
            }
            webgate_mcp::run_http(server, addr, auth_token).await?;
        }
        Command::Doctor => doctor()?,
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_loopback_host;

    #[test]
    fn loopback_detection() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("::1"));
        assert!(is_loopback_host("localhost"));
        assert!(!is_loopback_host("0.0.0.0"));
        assert!(!is_loopback_host("192.168.1.10"));
    }
}
