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
        Command::Doctor => {
            println!("WebGate scaffold: Rust executable is available.");
            println!(
                "Browser, provider, connector, and crawler integrations are not configured yet."
            );
        }
    }

    Ok(())
}
