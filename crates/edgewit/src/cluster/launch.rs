//! Starting a node in a cluster (ADR 0022): Raft, the transport listener, discovery and the sync of the local
//! catalog, before the HTTP API is served.

use std::{io, net::SocketAddr, sync::Arc};

use axum::Router;
use edgewit_core::engine::Engine;
use rustls::ClientConfig;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use super::{
    Cluster, discovery, jobs, replication, route, search_copies, segments, sync, transport,
};
use crate::{config::Config, node::Node};

/// A started cluster node.
pub struct Launched {
    /// The HTTP API, coordinating over the cluster.
    pub api: Router,
    pub cluster: Arc<Cluster>,
    /// What the node coordinates with.
    pub context: Arc<route::Context>,
    /// Where the transport listens.
    pub transport: SocketAddr,
}

/// Starts this node's part in the cluster: opens Raft, binds `transport.host:transport.port` and serves the
/// transport (nodes authenticate each other with mutual TLS, `transport.tls.*`), brings the local catalog and shards to
/// the last state this node applied, and starts discovery. Returns the API to serve.
///
/// # Errors
///
/// A node that holds indices but was never part of a cluster (its data would be dropped), cluster files that cannot
/// be opened, or a transport address that cannot be bound.
pub async fn launch(config: &Config, engine: Arc<Engine>, node: Arc<Node>) -> io::Result<Launched> {
    // A single node's indices wait in `import` while the node joins empty (ADR 0025).
    let importing = {
        let (engine, data_dir) = (Arc::clone(&engine), config.data_dir.clone());
        tokio::task::spawn_blocking(move || super::import::prepare(&engine, &data_dir))
            .await
            .map_err(io::Error::other)??
    };
    let host = config.transport.host.unwrap_or_else(|| config.bind.ip());
    let listener = TcpListener::bind((host, config.transport.port))
        .await
        .map_err(|err| {
            io::Error::new(
                err.kind(),
                format!(
                    "cannot bind transport {host}:{}: {err}",
                    config.transport.port
                ),
            )
        })?;
    let transport_addr = listener.local_addr()?;
    let (acceptor, client_tls) = tls(config, &node)?;
    if let Some(warning) =
        crate::security::warnings::transport_warning(transport_addr, acceptor.is_some())
    {
        tracing::warn!("{warning}");
    }
    let cluster = Cluster::start(config, &node, transport_addr, client_tls).await?;
    node.cluster.set(Arc::downgrade(&cluster)).ok();
    // Before any request: a node opens only the shards the cluster gave it.
    sync::apply(&cluster, &engine, &node, &cluster.state());
    let inner = crate::app_in_cluster(
        Arc::clone(&engine),
        Arc::clone(&node),
        Some(Arc::clone(&cluster)),
    );
    let context = Arc::new(route::Context {
        cluster: Arc::clone(&cluster),
        engine: Arc::clone(&engine),
        node: Arc::clone(&node),
        inner,
    });
    engine.set_peers(Arc::new(jobs::Gateway {
        context: Arc::clone(&context),
    }));
    tokio::spawn(jobs::run(
        Arc::clone(&context),
        route::router(Arc::clone(&context)),
        std::time::Duration::from_secs(config.ism.job_interval_secs),
    ));
    tokio::spawn(super::disk::run(Arc::clone(&context)));
    tokio::spawn(super::decommission::run(Arc::clone(&context)));
    tokio::spawn(crate::ccr::follow::run(Arc::clone(&context)));
    tokio::spawn(crate::ccr::watch::run(Arc::clone(&context)));
    let source = crate::forward::run::Source {
        engine: Arc::clone(&engine),
        node: Arc::clone(&node),
        cluster: Some(Arc::clone(&context)),
    };
    source.start_jobs(&route::router(Arc::clone(&context)));
    tokio::spawn(jobs::run_sm(
        Arc::clone(&context),
        route::router(Arc::clone(&context)),
    ));
    let transport_app = transport::router(Arc::clone(&context), config.limits.max_body_bytes);
    tokio::spawn(crate::serve_limited(
        listener,
        transport_app,
        acceptor,
        crate::Connections::from(&config.limits).counted_as(crate::Counted::Nodes),
        std::future::pending(),
    ));
    tokio::spawn(discovery::run(Arc::clone(&cluster)));
    tokio::spawn(super::reach::watch(Arc::clone(&cluster)));
    if importing {
        tokio::spawn(super::import::run(
            Arc::clone(&context),
            config.data_dir.clone(),
        ));
    }
    follow(&cluster, engine, node);
    tracing::info!(
        "node [{}] in cluster [{}]: transport on {transport_addr}, published as {}",
        cluster.local.name,
        cluster.name,
        cluster.local.transport
    );
    Ok(Launched {
        api: route::router(Arc::clone(&context)),
        context,
        cluster,
        transport: transport_addr,
    })
}

/// Keeps this node's copies and metadata in step with the cluster, from now until the process ends.
fn follow(cluster: &Arc<Cluster>, engine: Arc<Engine>, node: Arc<Node>) {
    engine.set_replicator(Arc::new(replication::Replicas {
        cluster: Arc::clone(cluster),
    }));
    tokio::spawn(replication::run(Arc::clone(cluster), Arc::clone(&engine)));
    tokio::spawn(search_copies::run(Arc::clone(cluster), Arc::clone(&engine)));
    tokio::spawn(segments::look::run(
        Arc::clone(cluster),
        Arc::clone(&engine),
    ));
    tokio::spawn(crate::ingestion::readers::run(
        Arc::clone(&engine),
        Arc::clone(&node),
        Some(Arc::clone(cluster)),
    ));
    tokio::spawn(sync::run(Arc::clone(cluster), engine, node));
}

/// Transport TLS, when it is on: for the nodes that call and for calling them. `node` shows its certificate.
fn tls(config: &Config, node: &Node) -> io::Result<(Option<TlsAcceptor>, Option<ClientConfig>)> {
    let tls = crate::tls::transport::from_config(&config.transport.tls);
    let Some(tls) = tls.map_err(io::Error::other)? else {
        return Ok((None, None));
    };
    node.nodes
        .check_own(&tls.identity)
        .map_err(io::Error::other)?;
    node.shows(|certificates| &certificates.transport, tls.identity);
    Ok((Some(tls.acceptor), Some(tls.client)))
}
