//! Accept loop for the binary: HTTP/1.1 and h2c with hyper's timers on (ADR 0001), and a bounded graceful drain
//! (spec §2 C8).
//!
//! `axum::serve` gives hyper no timer, so hyper's 30 s header-read timeout never runs and a client that never
//! finishes its headers holds a connection forever. This loop is `axum::serve` with a `TokioTimer`.

use std::{future::Future, time::Duration};

use axum::Router;
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use tokio::net::{TcpListener, TcpStream};

/// How long to wait after a failed `accept` (for example, out of file descriptors) before trying again.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// How long requests in flight may run after shutdown is triggered. Bounded so `docker stop` (10 s by default)
/// never needs to escalate to SIGKILL.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// Serves `app` on every connection `listener` accepts until `shutdown` resolves, then stops accepting and returns
/// once every open connection has closed gracefully, or after [`DRAIN_LIMIT`].
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let graceful = GracefulShutdown::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => spawn_connection(stream, app.clone(), &graceful),
                Err(_) => tokio::time::sleep(ACCEPT_BACKOFF).await,
            },
        }
    }
    drop(listener);
    tokio::time::timeout(DRAIN_LIMIT, graceful.shutdown())
        .await
        .ok();
}

fn spawn_connection(stream: TcpStream, app: Router, graceful: &GracefulShutdown) {
    let service = TowerToHyperService::new(app);
    let watcher = graceful.watcher();
    tokio::spawn(async move {
        let mut builder = Builder::new(TokioExecutor::new());
        builder.http1().timer(TokioTimer::new());
        let connection = builder.serve_connection(TokioIo::new(stream), service);
        // A failed connection (client reset, header-read timeout) concerns only that client.
        watcher.watch(connection).await.ok();
    });
}

#[cfg(test)]
mod tests;
