use anyhow::Result;
use axum::serve;
use clap::{Parser, Subcommand};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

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
    /// Print a short diagnostic summary.
    Doctor,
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
            let address = format!("{host}:{port}");
            let listener = TcpListener::bind(&address).await?;
            tracing::info!(%address, "WebGate API listening");
            serve(listener, webgate_api::router()).await?;
        }
        Command::Mcp => {
            // MCP server over stdio
            use std::io::{self, BufRead, Write};
            
            let stdin = io::stdin();
            let stdout = io::stdout();
            let mut stdout = stdout.lock();
            
            for line in stdin.lock().lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                
                // Parse JSON-RPC request
                let request: serde_json::Value = serde_json::from_str(&line)?;
                
                let response = handle_mcp_request(request).await?;
                
                // Write response
                serde_json::to_writer(&mut stdout, &response)?;
                stdout.write_all(b"\n")?;
                stdout.flush()?;
            }
        }
        Command::Doctor => {
            println!("WebGate scaffold: Rust executable is available.");
            println!(
                "Browser, provider, connector, and crawler integrations are not configured yet."
            );
        }
    }

    Ok(())
}

async fn handle_mcp_request(request: serde_json::Value) -> Result<serde_json::Value> {
    let method = request["method"].as_str().unwrap_or("");
    let id = request["id"].clone();
    
    match method {
        "initialize" => {
            Ok(serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "webgate",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }))
        }
        "tools/list" => {
            Ok(serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {
                            "name": "search",
                            "description": "Search across configured connectors",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "query": {"type": "string"},
                                    "limit": {"type": "number"}
                                },
                                "required": ["query"]
                            }
                        },
                        {
                            "name": "fetch",
                            "description": "Fetch content from a URL",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "url": {"type": "string"}
                                },
                                "required": ["url"]
                            }
                        }
                    ]
                }
            }))
        }
        _ => {
            Ok(serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": "Method not found"
                }
            }))
        }
    }
}
