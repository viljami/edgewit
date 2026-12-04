//! Edgewit server binary: binds port 9200 and serves `edgewit::app()` (ADR 0001).

use tokio::net::TcpListener;

/// Hard-coded until configuration arrives (T-005).
const BIND_ADDRESS: &str = "0.0.0.0:9200";

#[tokio::main]
async fn main() -> std::io::Result<()> {
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!("edgewit {}", edgewit_core::VERSION);
        return Ok(());
    }
    let listener = TcpListener::bind(BIND_ADDRESS).await?;
    axum::serve(listener, edgewit::app()).await
}
