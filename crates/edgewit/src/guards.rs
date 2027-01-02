//! The cluster settings that protect a cluster from its clients (ADR 0133), checked before a request runs:
//! `action.destructive_requires_name` refuses to delete, close or open indices by wildcard or `_all`;
//! `cluster.blocks.read_only` refuses every change of documents and metadata, and
//! `cluster.blocks.read_only_allow_delete` all of them but deleting an index; `cluster.blocks.create_index` refuses
//! `PUT /{index}` only, not the indices that writes, rollovers and resizes make, as in OpenSearch (ADR 0444). Reads, `_refresh`, `_flush` and
//! snapshots go on, and so do the audit log and the security API, which must stay able to shut a user out.

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    setting::flatten,
};
use edgewit_security::action::{self, Access};
use serde_json::{Map, Value};

use crate::{error::OpenSearchError, node::Node};

pub(crate) const REQUIRES_NAME: &str = "action.destructive_requires_name";
pub(crate) const READ_ONLY: &str = "cluster.blocks.read_only";
pub(crate) const ALLOW_DELETE: &str = "cluster.blocks.read_only_allow_delete";
pub(crate) const CREATE_INDEX: &str = "cluster.blocks.create_index";

/// The changes that name no index in OpenSearch's answer, besides every `indices:data/write/…`.
const OF_THE_CLUSTER: &[&str] = &[
    "cluster:admin/component_template/delete",
    "cluster:admin/component_template/put",
    "cluster:admin/ingest/pipeline/delete",
    "cluster:admin/ingest/pipeline/put",
    "cluster:admin/opendistro/ism/managedindex/add",
    "cluster:admin/opendistro/ism/managedindex/change",
    "cluster:admin/opendistro/ism/managedindex/remove",
    "cluster:admin/opendistro/ism/managedindex/retry",
    "cluster:admin/opendistro/ism/policy/delete",
    "cluster:admin/opendistro/ism/policy/write",
    "cluster:admin/opendistro/rollup/delete",
    "cluster:admin/opendistro/rollup/index",
    "cluster:admin/opendistro/rollup/start",
    "cluster:admin/opendistro/rollup/stop",
    "cluster:admin/opendistro/transform/delete",
    "cluster:admin/opendistro/transform/index",
    "cluster:admin/opendistro/transform/start",
    "cluster:admin/opendistro/transform/stop",
    "cluster:admin/search/pipeline/delete",
    "cluster:admin/search/pipeline/put",
    "cluster:admin/opensearch/snapshot_management/policy/delete",
    "cluster:admin/opensearch/snapshot_management/policy/start",
    "cluster:admin/opensearch/snapshot_management/policy/stop",
    "cluster:admin/opensearch/snapshot_management/policy/write",
    "cluster:admin/plugins/replication/autofollow/update",
    "cluster:admin/remotestore/restore",
    "cluster:admin/repository/delete",
    "cluster:admin/repository/put",
    "cluster:admin/reroute",
    "cluster:admin/decommission/awareness/delete",
    "cluster:admin/decommission/awareness/put",
    "cluster:admin/routing/awareness/weights/delete",
    "cluster:admin/routing/awareness/weights/put",
    "cluster:admin/snapshot/restore",
    "cluster:admin/synonyms/delete",
    "cluster:admin/synonyms/put",
    "cluster:admin/voting_config/add_exclusions",
    "cluster:admin/voting_config/clear_exclusions",
    "indices:admin/data_stream/create",
    "indices:admin/data_stream/delete",
    "indices:admin/forcemerge",
    "indices:admin/index_template/delete",
    "indices:admin/index_template/put",
    "indices:admin/plugins/replication/index/pause",
    "indices:admin/plugins/replication/index/resume",
    "indices:admin/plugins/replication/index/start",
    "indices:admin/plugins/replication/index/stop",
    "indices:admin/_tier/cancel",
    "indices:admin/_tier/hot_to_warm",
    "indices:admin/_tier/warm_to_hot",
    "indices:admin/settings/update",
    "indices:admin/template/delete",
    "indices:admin/template/put",
];

/// The changes of indices that exist, which OpenSearch's answer names.
const OF_INDICES: &[&str] = &[
    "indices:admin/aliases",
    "indices:admin/close",
    "indices:admin/ingestion/pause",
    "indices:admin/ingestion/resume",
    "indices:admin/mapping/put",
    "indices:admin/open",
    "indices:admin/rollover",
];

/// In the extensions of a request the node makes for itself that no block may refuse: writing the audit log.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Exempt;

/// What the settings in effect ask for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Guards {
    pub requires_name: bool,
    pub read_only: bool,
    pub allow_delete: bool,
    pub creation: Creation,
}

/// What `cluster.blocks.create_index` makes of `PUT /{index}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Creation {
    #[default]
    Allowed,
    Blocked,
}

impl Guards {
    /// Whether a block refuses changes, so the node's own jobs that write wait too.
    #[must_use]
    pub fn blocked(self) -> bool {
        self.read_only || self.allow_delete
    }

    /// The blocks that refuse a change, as OpenSearch describes them; deleting an index passes the second one.
    fn blocks(self, deletes_index: bool) -> Option<String> {
        let blocks: Vec<&str> = [
            (self.read_only, "FORBIDDEN/6/cluster read-only (api)"),
            (
                self.allow_delete && !deletes_index,
                "FORBIDDEN/13/cluster read-only / allow delete (api)",
            ),
        ]
        .into_iter()
        .filter_map(|(on, block)| on.then_some(block))
        .collect();
        (!blocks.is_empty()).then(|| format!("blocked by: [{}];", blocks.join(", ")))
    }
}

/// What a request changes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Change {
    /// Documents, or metadata OpenSearch's answer names no index of.
    Cluster,
    /// `PUT /_cluster/settings`, which must stay able to lift a block.
    Settings,
    /// The index with this name, which it creates.
    Creates(String),
    /// The indices this expression reaches.
    Indices(String),
    /// Deletes the indices this expression reaches.
    Deletes(String),
}

impl Change {
    /// What `method path` changes, if anything a block refuses.
    fn of(method: &Method, path: &str) -> Option<Self> {
        if !matches!(*method, Method::PUT | Method::POST | Method::DELETE) {
            return None;
        }
        // The permission table knows an expression by its place in the path, but not `_all`.
        let (first, rest) = path
            .trim_start_matches('/')
            .split_once('/')
            .map_or((path.trim_start_matches('/'), None), |(first, rest)| {
                (first, Some(rest))
            });
        let every = action::percent_decode(first) == "_all";
        let first = if every { "*" } else { first };
        let path = rest.map_or_else(|| format!("/{first}"), |rest| format!("/{first}/{rest}"));
        let Access::Check(required) = action::classify(method.as_str(), &path) else {
            return None;
        };
        match required.body {
            Some(action::Body::Alias {
                index: Some(expr), ..
            }) => return Some(Self::Indices(expr)),
            Some(
                action::Body::Aliases | action::Body::Alias { .. } | action::Body::DataStreams,
            ) => return Some(Self::Cluster),
            _ => {}
        }
        let named = required.indices.into_iter().next();
        let action = required
            .cluster
            .first()
            .copied()
            .or_else(|| named.as_ref().map(|(action, _)| *action))?;
        let expr = named.map(|(_, expr)| expr).unwrap_or_default();
        match action {
            "cluster:admin/settings/update" => Some(Self::Settings),
            "indices:admin/create" => Some(Self::Creates(expr)),
            "indices:admin/delete" => Some(Self::Deletes(expr)),
            _ if OF_INDICES.contains(&action) => Some(Self::Indices(expr)),
            _ if action.starts_with("indices:data/write/") || OF_THE_CLUSTER.contains(&action) => {
                Some(Self::Cluster)
            }
            _ => None,
        }
    }

    /// The expression of a request that deletes, closes or opens indices.
    fn destroys(&self, path: &str) -> Option<&str> {
        match self {
            Self::Deletes(expr) => Some(expr),
            Self::Indices(expr) if path.ends_with("/_close") || path.ends_with("/_open") => {
                Some(expr)
            }
            _ => None,
        }
    }
}

/// `router` behind the guards of `node`.
pub fn layer(router: Router, engine: Arc<Engine>, node: Arc<Node>) -> Router {
    router.layer(middleware::from_fn_with_state((engine, node), guard))
}

async fn guard(
    State((engine, node)): State<(Arc<Engine>, Arc<Node>)>,
    request: Request,
    next: Next,
) -> Response {
    let guards = node.settings.guards();
    if guards == Guards::default() || request.extensions().get::<Exempt>().is_some() {
        return next.run(request).await;
    }
    let path = request.uri().path();
    let Some(change) = Change::of(request.method(), path) else {
        return next.run(request).await;
    };
    if guards.requires_name && change.destroys(path).is_some_and(is_wildcard) {
        return OpenSearchError::illegal_argument(
            "Wildcard expressions or all indices are not allowed",
        )
        .into_response();
    }
    if guards.creation == Creation::Blocked
        && matches!(change, Change::Creates(_))
        && is_one_name(path)
    {
        return OpenSearchError::plugin(
            StatusCode::FORBIDDEN,
            "index_create_block_exception",
            "blocked by: [FORBIDDEN/10/cluster create-index blocked (api)];".to_owned(),
        )
        .into_response();
    }
    let Some(blocks) = guards.blocks(matches!(change, Change::Deletes(_))) else {
        return next.run(request).await;
    };
    let reason = match &change {
        Change::Cluster => blocks,
        Change::Creates(name) => format!("index [{name}] {blocks}"),
        Change::Indices(expr) | Change::Deletes(expr) => {
            match engine.catalog().resolve(expr) {
                Ok(names) if !names.is_empty() => names
                    .iter()
                    .map(|name| format!("index [{name}] {blocks}"))
                    .collect::<Vec<_>>()
                    .concat(),
                // Nothing to change: the request answers why.
                _ => return next.run(request).await,
            }
        }
        Change::Settings => {
            let (parts, body) = request.into_parts();
            let Ok(body) = to_bytes(body, usize::MAX).await else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            if lifts_a_block(&body) {
                return next.run(Request::from_parts(parts, Body::from(body))).await;
            }
            blocks
        }
    };
    OpenSearchError::from(IndexError::of(ErrorKind::ClusterBlockException, reason)).into_response()
}

/// Whether `path` is `/{index}`.
fn is_one_name(path: &str) -> bool {
    !path.trim_matches('/').contains('/')
}

/// Whether OpenSearch counts `expr` as a wildcard. `_all` is `*` by now.
fn is_wildcard(expr: &str) -> bool {
    expr.contains('*')
}

/// Whether `body` changes one of the two blocks and nothing else, as OpenSearch lets through, or is no JSON, which
/// the request itself refuses.
fn lifts_a_block(body: &[u8]) -> bool {
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return true;
    };
    let names: Vec<String> = ["persistent", "transient"]
        .into_iter()
        .filter_map(|section| body.get(section))
        .flat_map(|settings| {
            let mut flat = Map::new();
            flatten("", settings, &mut flat);
            flat.into_iter().map(|(name, _)| name)
        })
        .collect();
    matches!(names.as_slice(), [name] if name == READ_ONLY || name == ALLOW_DELETE)
}

#[cfg(test)]
mod tests;
