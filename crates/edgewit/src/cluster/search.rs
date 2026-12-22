//! `_search`, `_count` and `_msearch` in a cluster (ADR 0022). The coordinating node finds the node of every searched
//! shard, asks each node for the query phase of its shards ([`shard_phase`], over the transport), and reduces the
//! partials with the single node's reduce (`edgewit_core::search::partial`). A shard without a live node is
//! reported as failed in `_shards`, as OpenSearch does with `allow_partial_search_results`; when every shard fails,
//! the search fails.

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    restrict,
    search::{
        self,
        partial::{self, ShardPartial},
        request::SearchRequest,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Cluster, route::Context};
use crate::{
    error::OpenSearchError,
    indices::blocking,
    preference::{Candidate, Pick, Preference},
    security::{identity::Identity, restrictions::Reader},
};

pub mod secured;

/// How long a node may take for its shards.
const SHARD_TIMEOUT: Duration = Duration::from_secs(120);

/// What a coordinating node asks a node to search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardSearch {
    /// The index expression, as the client sent it.
    pub index: String,
    /// The `_search` (or `_count`) body, as the client sent it.
    pub body: Vec<u8>,
    pub from: Option<i64>,
    pub size: Option<i64>,
    pub dfs: bool,
    /// Count instead of search.
    pub count: bool,
    /// The shards to search, by index uuid and shard number.
    pub shards: Vec<(String, u32)>,
}

/// A node's answer, in `postcard`: aggregation states hold floats JSON cannot carry (infinities).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ShardAnswer {
    Search(Vec<ShardPartial>),
    Count(u64),
    /// The error, as the HTTP API renders it.
    Failed {
        status: u16,
        body: String,
    },
}

/// The partials a search gathered over this cluster.
pub struct Gathered {
    pub partials: Vec<ShardPartial>,
    /// Each searched index by name, for its mappings.
    pub metas: BTreeMap<String, IndexMeta>,
    /// The shards without a copy to read: index name and shard number.
    pub failed: Vec<(String, u32)>,
}

/// Runs the query phase of `request` (with no shards named) on a copy of every shard of `request.index` in this
/// cluster, chosen as `pick` says, and gathers the partials.
///
/// # Errors
///
/// A node's error, or the index's resolution failure.
pub async fn gather(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    request: &ShardSearch,
    only: Option<&[u32]>,
    pick: &Pick,
) -> Result<Gathered, Response> {
    let plan = plan(cluster, engine, &request.index, only, pick).map_err(OpenSearchError::from)?;
    gather_planned(cluster, engine, plan, request, &Reader::default()).await
}

async fn gather_planned(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    plan: Plan,
    request: &ShardSearch,
    reader: &Reader,
) -> Result<Gathered, Response> {
    let mut partials = Vec::new();
    for answer in fan_out(cluster, engine, &plan, request, reader).await? {
        match answer {
            ShardAnswer::Search(mut shards) => partials.append(&mut shards),
            ShardAnswer::Count(_) => {}
            ShardAnswer::Failed { status, body } => return Err(failed(status, body)),
        }
    }
    Ok(Gathered {
        partials,
        metas: plan.metas,
        failed: plan.failed,
    })
}

/// The shards of a search, by the node of the copy each is read from, and the ones without a copy to read.
pub(crate) struct Plan {
    pub(crate) by_node: BTreeMap<String, (Member, Vec<(String, u32)>)>,
    pub(crate) failed: Vec<(String, u32)>,
    pub(crate) metas: BTreeMap<String, IndexMeta>,
    /// Whether some shard is read from a replica.
    replicas: bool,
}

/// Which copy of each shard of `index` this node searches: among the live primary and in-sync replicas, as `pick`
/// says (ADR 0024).
pub(crate) fn plan(
    cluster: &Cluster,
    engine: &Engine,
    index: &str,
    only: Option<&[u32]>,
    pick: &Pick,
) -> Result<Plan, IndexError> {
    if !engine.is_recovered() {
        return Err(IndexError::recovering());
    }
    let mut names = engine.catalog().resolve(index)?;
    names.sort();
    let state = cluster.state();
    let turn = Preference::turn();
    let mut plan = Plan {
        by_node: BTreeMap::new(),
        failed: Vec::new(),
        metas: BTreeMap::new(),
        replicas: false,
    };
    for meta in names.iter().filter_map(|name| engine.catalog().get(name)) {
        for number in
            (0..meta.settings.number_of_shards).filter(|n| only.is_none_or(|only| only.contains(n)))
        {
            let candidates: Vec<Candidate<'_>> = state
                .copies(&meta.uuid, number)
                .map(|copies| {
                    let primary = copies.primary.iter().map(|node| Candidate {
                        node,
                        primary: true,
                    });
                    let replicas = copies
                        .replicas
                        .iter()
                        .filter(|node| copies.in_sync.contains(*node))
                        .map(|node| Candidate {
                            node,
                            primary: false,
                        });
                    primary
                        .chain(replicas)
                        .filter(|copy| state.live.contains(copy.node))
                        .collect()
                })
                .unwrap_or_default();
            let member = pick
                .pick(&candidates, &cluster.local.id, number, turn)
                .and_then(|copy| Some((state.members.get(copy.node)?, copy.primary)));
            match member {
                Some((member, primary)) => {
                    plan.replicas |= !primary;
                    plan.by_node
                        .entry(member.id.clone())
                        .or_insert_with(|| (member.clone(), Vec::new()))
                        .1
                        .push((meta.uuid.clone(), number));
                }
                None => plan.failed.push((meta.name.clone(), number)),
            }
        }
        plan.metas.insert(meta.name.clone(), meta);
    }
    Ok(plan)
}

/// `_search` over the cluster as `reader` may read it: the answer without `took`, as [`crate::search::answer`] gives
/// it on one node.
///
/// # Errors
///
/// Those of the search, from whichever node found them.
pub async fn answer(
    (cluster, engine, reader): (&Arc<Cluster>, &Arc<Engine>, &Reader),
    index: &str,
    parsed: SearchRequest,
    raw: &[u8],
    size: Option<i64>,
    preference: Preference,
) -> Result<Value, Response> {
    let only = preference.shards;
    // Top_hits, filters and rollups run on one node, over its primaries.
    let one_node = partial::needs_one_node(&parsed)
        || engine
            .catalog()
            .resolve(index)
            .unwrap_or_default()
            .iter()
            .filter_map(|name| engine.catalog().get(name))
            .any(|meta| meta.settings.rollup_index);
    let pick = if one_node {
        Pick::Primary
    } else {
        preference.copy
    };
    let mut plan =
        plan(cluster, engine, index, only.as_deref(), &pick).map_err(OpenSearchError::from)?;
    secured::prepare(&mut plan, reader, raw)?;
    let request = ShardSearch {
        index: index.to_owned(),
        body: raw.to_vec(),
        from: Some(i64::try_from(parsed.from).unwrap_or(i64::MAX)),
        size: size.or_else(|| i64::try_from(parsed.size).ok()),
        dfs: parsed.dfs,
        count: false,
        shards: Vec::new(),
    };
    let all_here = plan.by_node.keys().all(|id| *id == cluster.local.id) && !plan.replicas;
    if all_here && plan.failed.is_empty() || one_node {
        if !all_here || !plan.failed.is_empty() {
            return Err(OpenSearchError::illegal_argument(
                "top_hits, filters and rollup searches need every searched shard on the coordinating node in this \
                 version (ADR 0022)",
            )
            .into());
        }
        let (engine, index, raw) = (Arc::clone(engine), index.to_owned(), raw.to_vec());
        let (mut parsed, reader) = (parsed, reader.clone());
        return blocking(move || {
            let searched = crate::search::Searched {
                index: &index,
                reader: &reader,
                only: only.as_deref(),
            };
            crate::search::answer(&engine, &searched, &mut parsed, &raw, size)
        })
        .await
        .map_err(Response::from);
    }
    let collapse = parsed.collapse.clone();
    let mut body = reduce(
        gather_planned(cluster, engine, plan, &request, reader).await?,
        parsed,
    )
    .await?;
    if let Some(collapse) = collapse.filter(|collapse| !collapse.inner_hits.is_empty()) {
        super::collapse::expand(
            (cluster, engine, reader),
            index,
            raw,
            &collapse.field,
            &mut body,
        )
        .await?;
    }
    Ok(body)
}

/// The `_search` answer of the partials `gathered`, without `took`.
///
/// # Errors
///
/// `all shards failed` when no shard was searched, or what only the whole search can find.
pub async fn reduce(gathered: Gathered, parsed: SearchRequest) -> Result<Value, Response> {
    let Gathered {
        partials,
        metas,
        failed,
    } = gathered;
    if partials.is_empty() && !failed.is_empty() {
        return Err(all_shards_failed().into());
    }
    let result = blocking(move || {
        partial::reduce(partials, &metas, &parsed).map(|result| (result, parsed.size))
    })
    .await?;
    let mut body = crate::search::render_result(result.0, result.1);
    body["_shards"] = shards_with_failures(&failed, body["_shards"]["total"].as_u64().unwrap_or(0));
    Ok(body)
}

/// `_count` over the cluster: the count and `_shards`.
///
/// # Errors
///
/// Those of the count, from whichever node found them.
pub async fn count(
    (cluster, engine, reader): (&Arc<Cluster>, &Arc<Engine>, &Reader),
    index: &str,
    raw: &[u8],
    preference: Preference,
) -> Result<Value, Response> {
    let mut plan = plan(
        cluster,
        engine,
        index,
        preference.shards.as_deref(),
        &preference.copy,
    )
    .map_err(OpenSearchError::from)?;
    secured::prepare(&mut plan, reader, b"{}")?;
    let request = ShardSearch {
        index: index.to_owned(),
        body: raw.to_vec(),
        from: None,
        size: None,
        dfs: false,
        count: true,
        shards: Vec::new(),
    };
    let searched: usize = plan.by_node.values().map(|(_, shards)| shards.len()).sum();
    let mut total = 0;
    for answer in fan_out(cluster, engine, &plan, &request, reader).await? {
        match answer {
            ShardAnswer::Count(count) => total += count,
            ShardAnswer::Search(_) => {}
            ShardAnswer::Failed { status, body } => return Err(failed(status, body)),
        }
    }
    if searched == 0 && !plan.failed.is_empty() {
        return Err(all_shards_failed().into());
    }
    Ok(json!({"count": total, "_shards": shards_with_failures(&plan.failed, searched as u64)}))
}

/// Runs `request` on each node of `plan` with its shards as `reader` may read them, this node in process.
async fn fan_out(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    plan: &Plan,
    request: &ShardSearch,
    reader: &Reader,
) -> Result<Vec<ShardAnswer>, Response> {
    let identity = Identity::restricted(reader);
    let asks = plan.by_node.values().map(|(member, shards)| {
        let request = ShardSearch {
            shards: shards.clone(),
            ..request.clone()
        };
        let identity = identity.clone();
        async move {
            if member.id == cluster.local.id {
                let (engine, reader) = (Arc::clone(engine), reader.clone());
                return tokio::task::spawn_blocking(move || run_shards(&engine, &request, &reader))
                    .await
                    .map_err(|_| failed(500, "a shard search panicked".to_owned()));
            }
            let (path, body) = secured::encode(request, identity);
            let body = body.map_err(|err| failed(500, err.to_string()))?;
            let reply = cluster
                .client
                .send(
                    &member.transport,
                    axum::http::Method::POST,
                    path,
                    &axum::http::HeaderMap::new(),
                    Bytes::from(body),
                    SHARD_TIMEOUT,
                )
                .await
                .map_err(|err| failed(503, err.to_string()))?;
            if !reply.status.is_success() {
                return Err(failed(
                    reply.status.as_u16(),
                    String::from_utf8_lossy(&reply.body).into_owned(),
                ));
            }
            postcard::from_bytes(&reply.body).map_err(|err| failed(500, err.to_string()))
        }
    });
    futures_util::future::join_all(asks)
        .await
        .into_iter()
        .collect()
}

/// The transport endpoint: the query phase of the shards a coordinating node asks for, on this node.
pub async fn shard_phase(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(request) = postcard::from_bytes::<ShardSearch>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let engine = Arc::clone(&context.engine);
    let answer =
        tokio::task::spawn_blocking(move || run_shards(&engine, &request, &Reader::default()))
            .await;
    match answer.map(|answer| postcard::to_allocvec(&answer)) {
        Ok(Ok(bytes)) => bytes.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Searches (or counts on) the shards `request` names, on this node, as `reader` may read them.
pub(super) fn run_shards(engine: &Engine, request: &ShardSearch, reader: &Reader) -> ShardAnswer {
    let wanted: HashSet<(String, u32)> = request.shards.iter().cloned().collect();
    let run = || -> Result<ShardAnswer, IndexError> {
        let (targets, filters) = engine.copy_targets(&request.index, &wanted)?;
        let restrictions = reader.restrictions(targets.iter().map(|(meta, _)| meta))?;
        let (targets, filters) = restrict::apply(targets, filters, &restrictions);
        let body = search::request::body(&request.body)?;
        if request.count {
            let query = search::request::count(body.as_ref())?;
            return Ok(ShardAnswer::Count(search::count_filtered(
                &targets, &query, &filters,
            )?));
        }
        let mut parsed = search::request::search(body.as_ref(), request.from, request.size)?;
        parsed.dfs = request.dfs;
        parsed.filters = filters;
        Ok(ShardAnswer::Search(partial::shard_phase(
            &targets, &parsed,
        )?))
    };
    run().unwrap_or_else(|err| {
        let error = OpenSearchError::from(err);
        ShardAnswer::Failed {
            status: error.status().as_u16(),
            body: error.body().to_string(),
        }
    })
}

/// An error response's body with its `status`, as `_msearch` lists a failed search.
pub async fn error_body(response: Response) -> Value {
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    let mut body: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    body["status"] = json!(status);
    body
}

/// A node's error, as the client gets it.
pub(super) fn failed(status: u16, body: String) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (
        status,
        [(
            axum::http::header::CONTENT_TYPE,
            "application/json; charset=UTF-8",
        )],
        body,
    )
        .into_response()
}

/// OpenSearch's answer when no searched shard has a live node.
fn all_shards_failed() -> OpenSearchError {
    OpenSearchError::from(IndexError {
        kind: ErrorKind::SearchPhaseExecutionException,
        reason: "all shards failed".to_owned(),
        ..IndexError::recovering()
    })
}

/// `_shards` with the shards that had no live node as failures.
fn shards_with_failures(failed: &[(String, u32)], successful: u64) -> Value {
    let count = failed.len() as u64;
    let mut shards = json!({
        "total": successful + count,
        "successful": successful,
        "skipped": 0,
        "failed": count,
    });
    if !failed.is_empty() {
        shards["failures"] = failed
            .iter()
            .map(|(index, number)| {
                json!({
                    "shard": number,
                    "index": index,
                    "node": Value::Null,
                    "reason": {
                        "type": "no_shard_available_action_exception",
                        "reason": format!("[{index}][{number}] primary shard is not active"),
                    },
                })
            })
            .collect();
    }
    shards
}
