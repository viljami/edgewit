//! Starting a node in a cluster (ADR 0022): Raft, the transport listener, discovery and the sync of the local
//! catalog, before the HTTP API is served.

use std::{io, net::SocketAddr, sync::Arc};

use axum::Router;
use edgewit_core::engine::Engine;
use tokio::net::TcpListener;

use super::{Cluster, discovery, jobs, replication, route, sync, transport};
use crate::{auth::Guard, config::Config, node::Node};

/// A started cluster node.
pub struct Launched {
    /// The HTTP API, coordinating over the cluster.
    pub api: Router,
    pub cluster: Arc<Cluster>,
    /// Where the transport listens.
    pub transport: SocketAddr,
}

/// Starts this node's part in the cluster: opens Raft, binds `transport.host:transport.port` and serves the
/// transport (behind `transport_guard` when auth is enabled), brings the local catalog and shards to the last state
/// this node applied, and starts discovery. Returns the API to serve. `guard` is the HTTP API's: its token also
/// authenticates this node to the others.
///
/// # Errors
///
/// A node that holds indices but was never part of a cluster (its data would be dropped), cluster files that cannot
/// be opened, or a transport address that cannot be bound.
pub async fn launch(
    config: &Config,
    engine: Arc<Engine>,
    node: Arc<Node>,
    guard: Option<&Guard>,
    transport_guard: Option<Guard>,
) -> io::Result<Launched> {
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
    let tls =
        crate::tls::transport::from_config(&config.transport.tls).map_err(io::Error::other)?;
    let (acceptor, client_tls) = match tls {
        Some(tls) => (Some(tls.acceptor), Some(tls.client)),
        None => (None, None),
    };
    if let Some(warning) =
        crate::auth::transport_warning(&config.auth, transport_addr, acceptor.is_some())
    {
        tracing::warn!("{warning}");
    }
    let cluster = Cluster::start(
        config,
        &node,
        transport_addr,
        guard.and_then(Guard::authorization),
        client_tls,
    )
    .await?;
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
        std::time::Duration::from_secs(config.ism.job_interval_secs),
    ));
    let transport_app = transport::router(Arc::clone(&context));
    let transport_app = match transport_guard {
        Some(guard) => crate::auth::protect(transport_app, guard),
        None => transport_app,
    };
    match acceptor {
        Some(acceptor) => tokio::spawn(crate::serve_tls(
            listener,
            transport_app,
            acceptor,
            std::future::pending(),
        )),
        None => tokio::spawn(crate::serve(
            listener,
            transport_app,
            std::future::pending(),
        )),
    };
    tokio::spawn(discovery::run(Arc::clone(&cluster)));
    if importing {
        tokio::spawn(super::import::run(
            Arc::clone(&context),
            config.data_dir.clone(),
        ));
    }
    engine.set_replicator(Arc::new(replication::Replicas {
        cluster: Arc::clone(&cluster),
    }));
    tokio::spawn(replication::run(Arc::clone(&cluster), Arc::clone(&engine)));
    tokio::spawn(sync::run(Arc::clone(&cluster), engine, node));
    tracing::info!(
        "node [{}] in cluster [{}]: transport on {transport_addr}, published as {}",
        cluster.local.name,
        cluster.name,
        cluster.local.transport
    );
    Ok(Launched {
        api: route::router(context),
        cluster,
        transport: transport_addr,
    })
}
