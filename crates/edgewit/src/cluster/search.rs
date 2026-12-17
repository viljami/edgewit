//! `_search`, `_count` and `_msearch` in a cluster (ADR 0022). The coordinating node finds the node of every searched
//! shard, asks each node for the query phase of its shards ([`shard_phase`], over the transport), and reduces the
//! partials with the single node's reduce (`edgewit_core::search::partial`). A shard without a live node is
//! reported as failed in `_shards`, as OpenSearch does with `allow_partial_search_results`; when every shard fails,
//! the search fails.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Member, state::ShardState};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    search::{
        self, Target,
        partial::{self, ShardPartial},
        request::SearchRequest,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Cluster, route::Context};
use crate::{error::OpenSearchError, indices::blocking};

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

/// The shards of a search, by the node that holds them, and the ones without a live node.
struct Plan {
    by_node: BTreeMap<String, (Member, Vec<(String, u32)>)>,
    failed: Vec<(String, u32)>,
    metas: BTreeMap<String, IndexMeta>,
}

/// Which node holds each shard of `index` this node searches.
fn plan(
    cluster: &Cluster,
    engine: &Engine,
    index: &str,
    only: Option<&[u32]>,
) -> Result<Plan, IndexError> {
    if !engine.is_recovered() {
        return Err(IndexError::recovering());
    }
    let mut names = engine.catalog().resolve(index)?;
    names.sort();
    let state = cluster.state();
    let mut plan = Plan {
        by_node: BTreeMap::new(),
        failed: Vec::new(),
        metas: BTreeMap::new(),
    };
    for meta in names.iter().filter_map(|name| engine.catalog().get(name)) {
        for number in
            (0..meta.settings.number_of_shards).filter(|n| only.is_none_or(|only| only.contains(n)))
        {
            match state.shard(&meta.uuid, number) {
                ShardState::Started(member) => {
                    plan.by_node
                        .entry(member.id.clone())
                        .or_insert_with(|| (member.clone(), Vec::new()))
                        .1
                        .push((meta.uuid.clone(), number));
                }
                ShardState::Unassigned | ShardState::Initializing(_) => {
                    plan.failed.push((meta.name.clone(), number));
                }
            }
        }
        plan.metas.insert(meta.name.clone(), meta);
    }
    Ok(plan)
}

/// `_search` over the cluster: the answer without `took`, as [`crate::search::answer`] gives it on one node.
///
/// # Errors
///
/// Those of the search, from whichever node found them.
pub async fn answer(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    index: &str,
    parsed: SearchRequest,
    raw: &[u8],
    size: Option<i64>,
    only: Option<Vec<u32>>,
) -> Result<Value, Response> {
    let plan = plan(cluster, engine, index, only.as_deref()).map_err(OpenSearchError::from)?;
    let request = ShardSearch {
        index: index.to_owned(),
        body: raw.to_vec(),
        from: Some(i64::try_from(parsed.from).unwrap_or(i64::MAX)),
        size: size.or_else(|| i64::try_from(parsed.size).ok()),
        dfs: parsed.dfs,
        count: false,
        shards: Vec::new(),
    };
    let all_here = plan.by_node.keys().all(|id| *id == cluster.local.id);
    let rollup = plan.metas.values().any(|meta| meta.settings.rollup_index);
    if all_here && plan.failed.is_empty() || partial::needs_one_node(&parsed) || rollup {
        if !all_here || !plan.failed.is_empty() {
            return Err(OpenSearchError::illegal_argument(
                "collapse, top_hits and rollup searches need every searched shard on the coordinating node in this \
                 version (ADR 0022)",
            )
            .into());
        }
        let (engine, index, raw) = (Arc::clone(engine), index.to_owned(), raw.to_vec());
        let mut parsed = parsed;
        return blocking(move || {
            crate::search::answer(&engine, &index, &mut parsed, &raw, size, only.as_deref())
        })
        .await
        .map_err(Response::from);
    }
    let answers = fan_out(cluster, engine, &plan, &request).await?;
    let mut partials = Vec::new();
    for answer in answers {
        match answer {
            ShardAnswer::Search(mut shards) => partials.append(&mut shards),
            ShardAnswer::Count(_) => {}
            ShardAnswer::Failed { status, body } => return Err(failed(status, body)),
        }
    }
    if partials.is_empty() && !plan.failed.is_empty() {
        return Err(all_shards_failed().into());
    }
    let metas = plan.metas;
    let result = blocking(move || {
        partial::reduce(partials, &metas, &parsed).map(|result| (result, parsed.size))
    })
    .await?;
    let mut body = crate::search::render_result(result.0, result.1);
    body["_shards"] =
        shards_with_failures(&plan.failed, body["_shards"]["total"].as_u64().unwrap_or(0));
    Ok(body)
}

/// `_count` over the cluster: the count and `_shards`.
///
/// # Errors
///
/// Those of the count, from whichever node found them.
pub async fn count(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    index: &str,
    raw: &[u8],
    only: Option<Vec<u32>>,
) -> Result<Value, Response> {
    let plan = plan(cluster, engine, index, only.as_deref()).map_err(OpenSearchError::from)?;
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
    for answer in fan_out(cluster, engine, &plan, &request).await? {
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

/// Runs `request` on each node of `plan` with its shards, this node in process.
async fn fan_out(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    plan: &Plan,
    request: &ShardSearch,
) -> Result<Vec<ShardAnswer>, Response> {
    let asks = plan.by_node.values().map(|(member, shards)| {
        let request = ShardSearch {
            shards: shards.clone(),
            ..request.clone()
        };
        async move {
            if member.id == cluster.local.id {
                let engine = Arc::clone(engine);
                return tokio::task::spawn_blocking(move || run_shards(&engine, &request))
                    .await
                    .map_err(|_| failed(500, "a shard search panicked".to_owned()));
            }
            let body =
                postcard::to_allocvec(&request).map_err(|err| failed(500, err.to_string()))?;
            let reply = cluster
                .client
                .send(
                    &member.transport,
                    axum::http::Method::POST,
                    "/_cluster_internal/search",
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
    let answer = tokio::task::spawn_blocking(move || run_shards(&engine, &request)).await;
    match answer.map(|answer| postcard::to_allocvec(&answer)) {
        Ok(Ok(bytes)) => bytes.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Searches (or counts on) the shards `request` names, on this node.
fn run_shards(engine: &Engine, request: &ShardSearch) -> ShardAnswer {
    let wanted: BTreeSet<&(String, u32)> = request.shards.iter().collect();
    let run = || -> Result<ShardAnswer, IndexError> {
        let (targets, filters) = engine.search_targets(&request.index)?;
        let targets: Vec<Target> = targets
            .into_iter()
            .filter(|(meta, shard)| wanted.contains(&(meta.uuid.clone(), shard.number())))
            .collect();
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
fn failed(status: u16, body: String) -> Response {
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
