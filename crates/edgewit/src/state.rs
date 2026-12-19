//! The router's state: the document engine, and through it the catalog (ADR 0005, 0006), and the node's identity
//! (ADR 0019). Index handlers take
//! `State<Arc<Catalog>>`, document handlers `State<Arc<Engine>>`.

use std::sync::Arc;

use axum::extract::FromRef;
use edgewit_core::{catalog::Catalog, engine::Engine};

#[derive(Debug, Clone)]
pub struct AppState {
    pub engine: Arc<Engine>,
    /// The node's identity (ADR 0019).
    pub node: Arc<crate::node::Node>,
    /// This node's part in a cluster (ADR 0022); `None` on a single node.
    pub cluster: Option<Arc<crate::cluster::Cluster>>,
    /// Open scrolls and points in time (ADR 0034).
    pub contexts: Arc<crate::contexts::Contexts>,
    /// The node's running tasks and kept task results (ADR 0041).
    pub tasks: Arc<crate::tasks::Tasks>,
}

impl FromRef<AppState> for Arc<crate::contexts::Contexts> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(&state.contexts)
    }
}

impl FromRef<AppState> for Option<Arc<crate::cluster::Cluster>> {
    fn from_ref(state: &AppState) -> Self {
        state.cluster.clone()
    }
}

impl FromRef<AppState> for Arc<crate::node::Node> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(&state.node)
    }
}

impl FromRef<AppState> for Arc<Engine> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(&state.engine)
    }
}

impl FromRef<AppState> for Arc<Catalog> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(state.engine.catalog())
    }
}
