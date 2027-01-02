//! `GET|POST /_cluster/allocation/explain` (ADR 0059): why a shard copy is unassigned, or why it stays where it is,
//! node by node, with the reasons of the allocation deciders allocation applies. With no body it explains the first
//! unassigned copy. A node outside a cluster explains its own state: it holds every primary, and no replica can go
//! anywhere. <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-allocation/>

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::{
    ClusterState,
    state::{Command, IndexShards, Kind, Metadata, search::Wanted},
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use serde_json::Value;

use crate::{
    cluster::Cluster, error::OpenSearchError, indices::blocking, node::Node, params,
    recovery::local, render,
};

pub(crate) mod shape;

/// The parameters this route accepts.
const ALLOWED: &[&str] = &["include_yes_decisions", "include_disk_info"];

/// What the request asks to explain: OpenSearch's `ClusterAllocationExplainRequest`.
#[derive(Debug, Default)]
struct Request {
    index: Option<String>,
    shard: Option<u64>,
    primary: Option<bool>,
    current_node: Option<String>,
    include_yes: bool,
}

impl Request {
    /// Whether it asks for any unassigned copy: it names nothing.
    fn any(&self) -> bool {
        self.index.is_none()
            && self.shard.is_none()
            && self.primary.is_none()
            && self.current_node.is_none()
    }

    /// The request as OpenSearch prints it in errors.
    fn shown(&self) -> String {
        let asked = if self.any() {
            "useAnyUnassignedShard=true".to_owned()
        } else {
            let or_null = |value: Option<String>| value.unwrap_or_else(|| "null".to_owned());
            let node = self
                .current_node
                .as_ref()
                .map(|node| format!(",currentNode={node}"))
                .unwrap_or_default();
            format!(
                "index={},shard={},primary?={}{node}",
                or_null(self.index.clone()),
                or_null(self.shard.map(|shard| shard.to_string())),
                or_null(self.primary.map(|primary| primary.to_string())),
            )
        };
        format!(
            "ClusterAllocationExplainRequest[{asked},includeYesDecisions?={}",
            self.include_yes
        )
    }

    /// The index, shard and kind of copy it names, or OpenSearch's validation error for those it leaves out.
    fn named(&self) -> Result<(&String, u64, bool), IndexError> {
        if let (Some(index), Some(shard), Some(primary)) = (&self.index, self.shard, self.primary) {
            return Ok((index, shard, primary));
        }
        let failures: Vec<String> = [
            (self.index.is_none(), "index must be specified"),
            (self.shard.is_none(), "shard must be specified"),
            (self.primary.is_none(), "primary must be specified"),
        ]
        .into_iter()
        .filter_map(|(missing, failure)| missing.then_some(failure))
        .zip(1..)
        .map(|(failure, at)| format!("{at}: {failure};"))
        .collect();
        Err(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            format!("Validation Failed: {}", failures.concat()),
        ))
    }
}

/// The copy to explain: of shard `shard` of index `uuid`, on `node` or unassigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub uuid: String,
    pub shard: usize,
    pub kind: Kind,
    pub node: Option<String>,
}

/// Handles `GET /_cluster/allocation/explain`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a body that does not parse, or nothing to explain; a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/_cluster/allocation/explain",
    responses((status = 200, description = "Why a shard copy is where it is.", content_type = "application/json"))
)]
pub async fn explain(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    params::boolean(&query, "include_disk_info")?;
    let mut request = parse(&body).map_err(OpenSearchError::from)?;
    request.include_yes = params::boolean(&query, "include_yes_decisions")?.unwrap_or(false);
    let state = match &cluster {
        Some(cluster) => (*cluster.state()).clone(),
        None => alone(&engine, &node).await?,
    };
    let target = find(&state, &request).map_err(OpenSearchError::from)?;
    let created = {
        let name = state.metadata.indices[&target.uuid].name.clone();
        let engine = Arc::clone(&engine);
        blocking(move || {
            Ok(engine
                .catalog()
                .get(&name)
                .map_or(0, |meta| meta.creation_date))
        })
        .await?
    };
    let body = shape::explanation(&state, &target, request.include_yes, created);
    Ok(crate::render::json(&body, pretty))
}

/// Handles `POST /_cluster/allocation/explain`, as [`explain`].
///
/// # Errors
///
/// As [`explain`].
#[utoipa::path(
    post,
    path = "/_cluster/allocation/explain",
    responses((status = 200, description = "Why a shard copy is where it is.", content_type = "application/json"))
)]
pub async fn explain_post(
    engine: State<Arc<Engine>>,
    node: State<Arc<Node>>,
    cluster: State<Option<Arc<Cluster>>>,
    uri: Uri,
    query: Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    explain(engine, node, cluster, uri, query, body).await
}

/// The request a body names; none for an empty one.
fn parse(body: &[u8]) -> Result<Request, IndexError> {
    let mut request = Request::default();
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(request);
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("failed to parse the request body: {err}")))?;
    let Value::Object(fields) = value else {
        return Err(IndexError::parse("request body must be an object"));
    };
    for (name, value) in fields {
        let wrong = || {
            IndexError::of(
                ErrorKind::XContentParseException,
                format!("[cluster/allocation/explain] failed to parse field [{name}]"),
            )
        };
        match name.as_str() {
            "index" => request.index = Some(value.as_str().ok_or_else(wrong)?.to_owned()),
            "shard" => request.shard = Some(value.as_u64().ok_or_else(wrong)?),
            "primary" => request.primary = Some(value.as_bool().ok_or_else(wrong)?),
            "current_node" => {
                request.current_node = Some(value.as_str().ok_or_else(wrong)?.to_owned());
            }
            _ => {
                return Err(IndexError::of(
                    ErrorKind::XContentParseException,
                    format!("[cluster/allocation/explain] unknown field [{name}]"),
                ));
            }
        }
    }
    Ok(request)
}

/// The state of a node outside a cluster: it alone, holding every primary of its open indices.
pub(crate) async fn alone(engine: &Arc<Engine>, node: &Node) -> Result<ClusterState, Response> {
    let engine = Arc::clone(engine);
    let indices = blocking(move || {
        Ok(engine
            .catalog()
            .list()
            .into_iter()
            .filter(|meta| !meta.closed)
            .map(|meta| {
                let shards = IndexShards {
                    name: meta.name,
                    shards: meta.settings.number_of_shards,
                    replicas: meta.settings.number_of_replicas,
                    searchable: meta.settings.searchable.is_some(),
                    tier: crate::tiers::of(&meta.settings),
                    search: Wanted {
                        copies: meta.settings.number_of_search_replicas(),
                        only: false,
                    },
                    ..IndexShards::default()
                };
                (meta.uuid, shards)
            })
            .collect::<BTreeMap<_, _>>())
    })
    .await?;
    let mut state = ClusterState::default();
    state.apply(&Command::Join(local(node)), 1);
    let metadata = Metadata {
        indices,
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 2);
    Ok(state)
}

/// The id of the node with id or name `wanted`.
fn node_id(state: &ClusterState, wanted: &str) -> Result<String, IndexError> {
    let mut members = state.members.values();
    members
        .find(|member| member.id == wanted || member.name == wanted)
        .map(|member| member.id.clone())
        .ok_or_else(|| {
            IndexError::illegal_argument(format!("failed to resolve [{wanted}], no matching nodes"))
        })
}

/// The copy `request` names, as OpenSearch's `findShardToExplain` picks it.
fn find(state: &ClusterState, request: &Request) -> Result<Target, IndexError> {
    if request.any() {
        return first_unassigned(state).ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "unable to find any unassigned shards to explain [{}]",
                request.shown()
            ))
        });
    }
    let (index, shard, primary) = request.named()?;
    let (uuid, meta) = state
        .metadata
        .indices
        .iter()
        .find(|(_, meta)| meta.name == *index)
        .ok_or_else(|| IndexError::not_found(index))?;
    let shard = usize::try_from(shard).unwrap_or(usize::MAX);
    let copies = state
        .allocation
        .get(uuid)
        .and_then(|shards| shards.get(shard))
        .ok_or_else(|| IndexError::illegal_argument("no such shard"))?;
    let named = request
        .current_node
        .as_ref()
        .map(|wanted| node_id(state, wanted))
        .transpose()?;
    let target = |kind: Kind, node: Option<String>| Target {
        uuid: uuid.clone(),
        shard,
        kind,
        node,
    };
    let nothing = || {
        IndexError::illegal_argument(format!(
            "unable to find any shards to explain [{}] in the routing table",
            request.shown()
        ))
    };
    if primary && meta.search.only {
        return Err(nothing());
    }
    if primary {
        if let (Some(named), Some(wanted)) = (&named, &request.current_node)
            && copies.primary.as_ref() != Some(named)
        {
            return Err(IndexError::illegal_argument(format!(
                "unable to find primary shard assigned to node [{wanted}]"
            )));
        }
        return Ok(target(Kind::Primary, copies.primary.clone()));
    }
    if let (Some(named), Some(wanted)) = (&named, &request.current_node) {
        let on = |kind: Kind, nodes: &[String]| {
            nodes
                .contains(named)
                .then(|| target(kind, Some(named.clone())))
        };
        return on(Kind::Replica, &copies.replicas)
            .or_else(|| on(Kind::Search, &copies.search.nodes))
            .ok_or_else(|| {
                IndexError::illegal_argument(format!(
                    "unable to find a replica shard assigned to node [{wanted}]"
                ))
            });
    }
    let wanted = usize::try_from(meta.replicas).unwrap_or(usize::MAX);
    if meta.search.only || (wanted == 0 && copies.replicas.is_empty()) {
        let search = &copies.search;
        if meta.search.copies == 0 {
            return Err(nothing());
        }
        let missing = search.nodes.len() < usize::try_from(meta.search.copies).unwrap_or(0);
        let node = search.nodes.first().filter(|_| !missing);
        return Ok(target(Kind::Search, node.cloned()));
    }
    let unassigned = copies
        .replicas
        .iter()
        .find(|node| !state.live.contains(*node))
        .cloned()
        .map(Some)
        .or_else(|| (copies.replicas.len() < wanted).then_some(None));
    let node = unassigned.unwrap_or_else(|| {
        copies
            .replicas
            .iter()
            .find(|node| copies.in_sync.contains(*node))
            .or(copies.replicas.first())
            .cloned()
    });
    Ok(target(Kind::Replica, node))
}

/// The first copy that is not on a live node, by index name and shard: a primary before its replicas, a replica
/// waiting for its node before a missing one, then those that only search.
fn first_unassigned(state: &ClusterState) -> Option<Target> {
    let mut indices: Vec<(&String, &IndexShards)> = state.metadata.indices.iter().collect();
    indices.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    indices.into_iter().find_map(|(uuid, meta)| {
        let shards = state.allocation.get(uuid)?;
        let wanted = usize::try_from(meta.replicas).unwrap_or(usize::MAX);
        shards.iter().enumerate().find_map(|(shard, copies)| {
            let target = |kind: Kind, node: Option<String>| Target {
                uuid: uuid.clone(),
                shard,
                kind,
                node,
            };
            let search = usize::try_from(meta.search.copies).unwrap_or(usize::MAX);
            let missing_search = copies.search.nodes.len() < search;
            let missing_search = missing_search.then(|| target(Kind::Search, None));
            if meta.search.only {
                return missing_search;
            }
            if copies
                .primary
                .as_ref()
                .is_none_or(|node| !state.live.contains(node))
            {
                return Some(target(Kind::Primary, copies.primary.clone()));
            }
            if let Some(node) = copies
                .replicas
                .iter()
                .find(|node| !state.live.contains(*node))
            {
                return Some(target(Kind::Replica, Some(node.clone())));
            }
            let missing = copies.replicas.len() < wanted;
            missing
                .then(|| target(Kind::Replica, None))
                .or(missing_search)
        })
    })
}

#[cfg(test)]
mod tests;
