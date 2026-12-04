//! Accept loop for the binary: HTTP/1.1 and h2c with hyper's timers on (ADR 0001).
//!
//! `axum::serve` gives hyper no timer, so hyper's 30 s header-read timeout never runs and a client that never
//! finishes its headers holds a connection forever. This loop is `axum::serve` with a `TokioTimer`.

use std::time::Duration;

use axum::Router;
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use tokio::net::TcpListener;

/// How long to wait after a failed `accept` (for example, out of file descriptors) before trying again.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// Serves `app` on every connection `listener` accepts. Runs until the process exits.
pub async fn serve(listener: TcpListener, app: Router) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(ACCEPT_BACKOFF).await;
            continue;
        };
        let service = TowerToHyperService::new(app.clone());
        tokio::spawn(async move {
            let mut builder = Builder::new(TokioExecutor::new());
            builder.http1().timer(TokioTimer::new());
            // A failed connection (client reset, header-read timeout) concerns only that client.
            builder
                .serve_connection(TokioIo::new(stream), service)
                .await
                .ok();
        });
    }
}

#[cfg(test)]
mod tests;
