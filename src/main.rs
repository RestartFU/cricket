use anyhow::Result;
use cricket::{Config, Server};
#[tokio::main]
async fn main() -> Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .unwrap_or_else(|| "config.toml".into());
    let config = Config::load(path)?;
    let server = Server::bind(config).await?;
    println!("Listening on {}", server.local_addr()?);
    server
        .serve_until(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}
