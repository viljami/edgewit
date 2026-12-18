//! Accept loop for the binary: HTTP/1.1 and h2c with hyper's timers on (ADR 0001), or both over TLS (ADR 0021), and a
//! bounded graceful drain (spec §2 C8).
//!
//! `axum::serve` gives hyper no timer, so hyper's 30 s header-read timeout never runs and a client that never
//! finishes its headers holds a connection forever. This loop is `axum::serve` with a `TokioTimer`.

use std::{future::Future, net::SocketAddr, time::Duration};

use axum::{Router, extract::ConnectInfo, http::Request};
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

/// How long to wait after a failed `accept` (for example, out of file descriptors) before trying again.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// How long requests in flight may run after shutdown is triggered. Bounded so `docker stop` (10 s by default)
/// never needs to escalate to SIGKILL.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// How long a client may take to finish the TLS handshake; one that stalls holds nothing longer.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);

/// Serves `app` on every connection `listener` accepts until `shutdown` resolves, then stops accepting and returns
/// once every open connection has closed gracefully, or after [`DRAIN_LIMIT`].
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    serve_with(listener, app, None, shutdown).await;
}

/// [`serve`] over TLS: every connection first completes a handshake with `acceptor`; one that fails or takes longer
/// than [`HANDSHAKE_LIMIT`] is closed.
pub async fn serve_tls(
    listener: TcpListener,
    app: Router,
    acceptor: TlsAcceptor,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    serve_with(listener, app, Some(acceptor), shutdown).await;
}

async fn serve_with(
    listener: TcpListener,
    app: Router,
    tls: Option<TlsAcceptor>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let graceful = GracefulShutdown::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    spawn_connection(stream, peer, tls.clone(), app.clone(), &graceful);
                }
                Err(_) => tokio::time::sleep(ACCEPT_BACKOFF).await,
            },
        }
    }
    drop(listener);
    tokio::time::timeout(DRAIN_LIMIT, graceful.shutdown())
        .await
        .ok();
}

fn spawn_connection(
    stream: TcpStream,
    peer: SocketAddr,
    tls: Option<TlsAcceptor>,
    app: Router,
    graceful: &GracefulShutdown,
) {
    let watcher = graceful.watcher();
    tokio::spawn(async move {
        let Some(acceptor) = tls else {
            connection(stream, peer, app, watcher).await;
            return;
        };
        // A failed or stalled handshake concerns only that client.
        if let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE_LIMIT, acceptor.accept(stream)).await
        {
            connection(stream, peer, app, watcher).await;
        }
    });
}

/// Serves one connection. Every request carries the client's address as [`ConnectInfo`], as `axum::serve` gives it,
/// for the security layer's host role mappings (ADR 0031).
async fn connection(
    io: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    peer: SocketAddr,
    app: Router,
    watcher: hyper_util::server::graceful::Watcher,
) {
    let app = app.map_request(move |mut request: Request<_>| {
        request.extensions_mut().insert(ConnectInfo(peer));
        request
    });
    let service = TowerToHyperService::new(app);
    let mut builder = Builder::new(TokioExecutor::new());
    builder.http1().timer(TokioTimer::new());
    let connection = builder.serve_connection(TokioIo::new(io), service);
    // A failed connection (client reset, header-read timeout) concerns only that client.
    watcher.watch(connection).await.ok();
}

#[cfg(test)]
mod tests;
