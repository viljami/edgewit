//! OpenSearch's `cluster_manager_timeout`, and `master_timeout` as it was called before: how long a request that only
//! the elected cluster manager can carry out waits for one (ADR 0111).
//!
//! The layer takes the parameter off the request, so it means the same on every such route, and a coordinating node
//! finds the wait in the request's extensions. A single node is its own manager and has nothing to wait for. Neither has
//! a read of the cluster state, which any node answers from its own copy: there the parameter is only checked.

use std::time::Duration;

use axum::{
    Router,
    extract::{Query, Request},
    http::{Method, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};

use edgewit_core::error::IndexError;

use crate::{
    cluster::route::{Kind, classify},
    error::OpenSearchError,
    params,
};

const NAMES: [&str; 2] = ["cluster_manager_timeout", "master_timeout"];

/// How long a request waits for a cluster manager to be elected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManagerTimeout(pub Duration);

impl Default for ManagerTimeout {
    /// OpenSearch's 30 seconds.
    fn default() -> Self {
        Self(Duration::from_secs(30))
    }
}

/// `router` with the parameter taken off every request the cluster manager carries out.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(take))
}

async fn take(mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let kind = classify(request.method(), path);
    if !unknown_on(request.method(), request.uri())
        && (matches!(kind, Kind::Metadata | Kind::RemoteMetadata | Kind::Manager)
            || reads_state(request.method(), path))
    {
        match timeout_of(request.uri()) {
            Ok(Some(timeout)) => {
                if common(request.uri())
                    && let Some(uri) = params::without(request.uri(), &NAMES)
                {
                    *request.uri_mut() = uri;
                }
                request.extensions_mut().insert(timeout);
            }
            Ok(None) => {}
            Err(refused) => return refused.into_response(),
        }
    }
    next.run(request).await
}

/// Whether OpenSearch does not know the parameter on the path of `uri`, though its cluster manager is asked there too.
fn unknown_on(method: &Method, uri: &Uri) -> bool {
    let segments: Vec<&str> = uri.path().trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["_data_stream", rest @ ..] => rest != ["_modify"],
        ["_cluster", "routing", .., "weights"] => *method == Method::GET,
        ["_cluster", "decommission", .., "_status"]
        | ["_ingest", .., "_simulate"]
        | ["_list", "wlm_stats", ..] => true,
        // Younger than the old name.
        ["_search", "pipeline", ..] => params::last(&params::pairs(uri), NAMES[1]).is_some(),
        _ => false,
    }
}

/// Whether the request reads the cluster state in OpenSearch, which asks the cluster manager for it.
fn reads_state(method: &Method, path: &str) -> bool {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    if !matches!(*method, Method::GET | Method::HEAD) {
        return matches!(
            segments.as_slice(),
            ["_index_template", "_simulate" | "_simulate_index", ..]
        );
    }
    match segments.as_slice() {
        // Every node answers these from its own copy of the mappings.
        ["_mapping", "field", ..] => false,
        [
            "_cluster",
            "decommission" | "health" | "routing" | "settings" | "state",
            ..,
        ]
        | ["_ingest" | "_search", "pipeline", ..]
        | [
            "_mapping"
            | "_mappings"
            | "_settings"
            | "_alias"
            | "_aliases"
            | "_index_template"
            | "_component_template"
            | "_template"
            | "_scripts"
            | "_synonyms"
            | "_snapshot"
            | "_list",
            ..,
        ] => true,
        ["_cat", table, ..] => matches!(
            *table,
            "allocation"
                | "cluster_manager"
                | "indices"
                | "master"
                | "nodeattrs"
                | "nodes"
                | "plugins"
                | "repositories"
                | "segments"
                | "shards"
                | "snapshots"
                | "templates"
                | "thread_pool"
        ),
        [name] => !name.is_empty() && !name.starts_with('_'),
        [name, "_mapping" | "_mappings"] | [name, "_settings" | "_alias" | "_aliases", ..] => {
            !name.starts_with('_')
        }
        _ => false,
    }
}

/// The wait `uri` asks for. `-1` does not wait at all, as in OpenSearch.
fn timeout_of(uri: &Uri) -> Result<Option<ManagerTimeout>, OpenSearchError> {
    let query: Vec<(String, String)> =
        Query::try_from_uri(uri).map_or_else(|_| Vec::new(), |Query(query)| query);
    let given = NAMES.map(|name| params::last(&query, name));
    let (name, value) = match given {
        [None, None] => return Ok(None),
        [Some(_), Some(_)] if common(uri) => return Err(both()),
        [Some(value), _] => (NAMES[0], value),
        [None, Some(value)] => (NAMES[1], value),
    };
    if common(uri) {
        params::time_value(&query, name)?;
    }
    Ok(Some(ManagerTimeout(if value.trim() == "-1" {
        Duration::ZERO
    } else {
        params::duration(value).unwrap_or(ManagerTimeout::default().0)
    })))
}

/// OpenSearch's refusal of a request that gives the wait by its old and its new name.
fn both() -> OpenSearchError {
    IndexError::parse(
        "Please only use one of the request parameters [master_timeout, cluster_manager_timeout].",
    )
    .into()
}

/// Whether the route takes both names, as OpenSearch's own do but for two. The plugins' routes, the voting exclusions
/// and the deployments check their parameters themselves.
fn common(uri: &Uri) -> bool {
    let path = uri.path();
    let own = [
        "/_plugins/",
        "/_cluster/voting_config_exclusions",
        "/_cluster/deployment/",
    ];
    !own.iter().any(|prefix| path.starts_with(prefix))
}
