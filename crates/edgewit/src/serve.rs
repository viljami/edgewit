//! Accept loop for the binary: HTTP/1.1 and h2c with hyper's timers on (ADR 0001), or both over TLS (ADR 0021), and a
//! bounded graceful drain (spec §2 C8).
//!
//! `axum::serve` gives hyper no timer, so hyper's 30 s header-read timeout never runs and a client that never
//! finishes its headers holds a connection forever. This loop is `axum::serve` with a `TokioTimer`, which also
//! closes an HTTP/1 keep-alive connection that sends no new request within that timeout. HTTP/2 connections get
//! `limits.max_concurrent_streams` and keep-alive pings, so a peer that stops answering is dropped; and at most
//! `limits.max_connections` connections are open at once, further clients waiting in the listen backlog.

mod path;

use std::{
    future::Future,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use axum::{Router, extract::ConnectInfo, http::Request};
use edgewit_security::certificate::Certificate;
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::{OwnedSemaphorePermit, Semaphore},
};
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

use crate::tls::session::Session;

/// How long to wait after a failed `accept` (for example, out of file descriptors) before trying again.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// How long requests in flight may run after shutdown is triggered. Bounded so `docker stop` (10 s by default)
/// never needs to escalate to SIGKILL.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// How long a client may take to finish the TLS handshake; one that stalls holds nothing longer.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);

/// How often an HTTP/2 connection is pinged, and how long the answer may take before the connection is closed.
const PING_INTERVAL: Duration = Duration::from_secs(30);
const PING_TIMEOUT: Duration = Duration::from_secs(20);

/// The limits on the connections a listener serves (`limits.*`).
#[derive(Debug, Clone, Copy)]
pub struct Connections {
    /// `limits.max_concurrent_streams`: the requests one HTTP/2 connection may have in flight.
    pub max_concurrent_streams: u32,
    /// `limits.max_connections`: the connections open at once.
    pub max_connections: usize,
    /// Which of them `_nodes/stats` counts.
    pub counted: Counted,
}

/// What the connections of a listener count as in `_nodes/stats`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    No,
    /// Those to the HTTP API: `http`.
    Api,
    /// Those of other nodes: `transport`.
    Nodes,
}

impl Counted {
    fn counts(self) -> Option<&'static Opened> {
        match self {
            Self::No => None,
            Self::Api => Some(&HTTP),
            Self::Nodes => Some(&NODES),
        }
    }
}

/// How many connections there are and were.
#[derive(Debug, Default)]
struct Opened {
    now: AtomicU64,
    ever: AtomicU64,
}

static HTTP: Opened = Opened {
    now: AtomicU64::new(0),
    ever: AtomicU64::new(0),
};

static NODES: Opened = Opened {
    now: AtomicU64::new(0),
    ever: AtomicU64::new(0),
};

/// How many connections of other nodes are open.
pub(crate) fn open_to_nodes() -> u64 {
    NODES.now.load(Relaxed)
}

/// `http` of `_nodes/stats`.
pub(crate) fn stats() -> Value {
    json!({"current_open": HTTP.now.load(Relaxed), "total_opened": HTTP.ever.load(Relaxed)})
}

/// A counted connection, for as long as it is open.
struct Open(&'static Opened);

impl Open {
    fn new(counts: &'static Opened) -> Self {
        counts.now.fetch_add(1, Relaxed);
        counts.ever.fetch_add(1, Relaxed);
        Self(counts)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.now.fetch_sub(1, Relaxed);
    }
}

impl Connections {
    /// The same, counted for `_nodes/stats` as `counted`.
    #[must_use]
    pub fn counted_as(self, counted: Counted) -> Self {
        Self { counted, ..self }
    }
}

impl Default for Connections {
    fn default() -> Self {
        let limits = crate::config::Limits::default();
        Self::from(&limits)
    }
}

impl From<&crate::config::Limits> for Connections {
    fn from(limits: &crate::config::Limits) -> Self {
        Self {
            max_concurrent_streams: limits.max_concurrent_streams,
            max_connections: usize::try_from(limits.max_connections).unwrap_or(usize::MAX),
            counted: Counted::No,
        }
    }
}

/// Serves `app` on every connection `listener` accepts until `shutdown` resolves, then stops accepting and returns
/// once every open connection has closed gracefully, or after [`DRAIN_LIMIT`].
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    serve_with(listener, app, None, Connections::default(), shutdown).await;
}

/// [`serve`] or [`serve_tls`] (when `tls` is set) with `connections` as the limits.
pub async fn serve_limited(
    listener: TcpListener,
    app: Router,
    tls: Option<TlsAcceptor>,
    connections: Connections,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    serve_with(listener, app, tls, connections, shutdown).await;
}

/// [`serve`] over TLS: every connection first completes a handshake with `acceptor`; one that fails or takes longer
/// than [`HANDSHAKE_LIMIT`] is closed.
pub async fn serve_tls(
    listener: TcpListener,
    app: Router,
    acceptor: TlsAcceptor,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    serve_with(
        listener,
        app,
        Some(acceptor),
        Connections::default(),
        shutdown,
    )
    .await;
}

async fn serve_with(
    listener: TcpListener,
    app: Router,
    tls: Option<TlsAcceptor>,
    connections: Connections,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let graceful = GracefulShutdown::new();
    let open = Arc::new(Semaphore::new(connections.max_connections.max(1)));
    tokio::pin!(shutdown);
    loop {
        // A connection is accepted only with a free slot; until then new clients wait in the backlog.
        let permit = tokio::select! {
            () = &mut shutdown => break,
            permit = Arc::clone(&open).acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => break,
            },
        };
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    let serving = Serving { tls: tls.clone(), app: app.clone(), connections, permit };
                    spawn_connection(stream, peer, serving, &graceful);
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

/// What one accepted connection is served with; its slot is given back when the connection ends.
struct Serving {
    tls: Option<TlsAcceptor>,
    app: Router,
    connections: Connections,
    permit: OwnedSemaphorePermit,
}

/// What the handshake of a TLS connection brought.
#[derive(Clone)]
struct Secured {
    session: Session,
    /// The certificate of the client, if it showed one.
    shown: Option<Arc<Certificate>>,
}

fn spawn_connection(
    stream: TcpStream,
    peer: SocketAddr,
    serving: Serving,
    graceful: &GracefulShutdown,
) {
    let watcher = graceful.watcher();
    tokio::spawn(async move {
        let Serving {
            tls,
            app,
            connections,
            permit,
        } = serving;
        let open = connections.counted.counts().map(Open::new);
        match tls {
            None => connection(stream, (peer, None), app, connections, watcher).await,
            // A failed or stalled handshake concerns only that client.
            Some(acceptor) => {
                if let Ok(Ok(stream)) =
                    tokio::time::timeout(HANDSHAKE_LIMIT, acceptor.accept(stream)).await
                {
                    let session = stream.get_ref().1;
                    let chain = session.peer_certificates();
                    let shown = chain.and_then(Certificate::new).map(Arc::new);
                    let session = Session::new(session);
                    let secured = Some(Secured { session, shown });
                    connection(stream, (peer, secured), app, connections, watcher).await;
                }
            }
        }
        drop((open, permit));
    });
}

/// Serves one connection. Every request carries the client's address as [`ConnectInfo`], as `axum::serve` gives it,
/// for the security layer's host role mappings (ADR 0032), and over TLS its [`Session`] and the certificate that the
/// client showed (ADR 0312).
async fn connection(
    io: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    (peer, secured): (SocketAddr, Option<Secured>),
    app: Router,
    connections: Connections,
    watcher: hyper_util::server::graceful::Watcher,
) {
    let app = app.map_request(move |mut request: Request<_>| {
        request.extensions_mut().insert(ConnectInfo(peer));
        if let Some(Secured { session, shown }) = &secured {
            request.extensions_mut().insert(session.clone());
            if let Some(certificate) = shown {
                request.extensions_mut().insert(Arc::clone(certificate));
            }
        }
        if let Some(uri) = path::trimmed(request.uri()) {
            *request.uri_mut() = uri;
        }
        crate::security::allowlist_api::note(&mut request);
        request
    });
    let service = TowerToHyperService::new(app);
    let mut builder = Builder::new(TokioExecutor::new());
    builder.http1().timer(TokioTimer::new());
    builder
        .http2()
        .timer(TokioTimer::new())
        .max_concurrent_streams(connections.max_concurrent_streams)
        .keep_alive_interval(PING_INTERVAL)
        .keep_alive_timeout(PING_TIMEOUT);
    let connection = builder.serve_connection(TokioIo::new(io), service);
    // A failed connection (client reset, header-read timeout) concerns only that client.
    watcher.watch(connection).await.ok();
}

#[cfg(test)]
mod tests;
