//! `_search`, `_count` and `_msearch` in a cluster (ADR 0022). The coordinating node finds the node of every searched
//! shard, asks each node for the query phase of its shards ([`shard_phase`], over the transport), and reduces the
//! partials with the single node's reduce (`edgewit_core::search::partial`). A shard without a live node is
//! reported as failed in `_shards`, as OpenSearch does with `allow_partial_search_results`; when every shard fails,
//! or one does and the client asked for all of them, the search fails.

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
    error::IndexError,
    restrict,
    search::{
        self,
        partial::{self, ShardPartial},
        request::SearchRequest,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use self::late::Left;
use super::{Cluster, route::Context};
use crate::{
    error::OpenSearchError,
    preference::{Only, Pick, Preference},
    search::{listening, searching},
    security::{identity::Identity, restrictions::Reader},
};

pub(super) mod late;
mod plan;
pub mod secured;

pub(crate) use plan::{Plan, Shards, plan};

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
    /// Whether a node stopped at the search's `timeout` with what it had found (ADR 0115).
    pub late: bool,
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
    only: &Only,
    pick: &Pick,
) -> Result<Gathered, Response> {
    let plan = plan(cluster, engine, &request.index, only, pick).map_err(OpenSearchError::from)?;
    gather_planned(cluster, engine, plan, request, &Reader::default()).await
}

async fn gather_planned(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    mut plan: Plan,
    request: &ShardSearch,
    reader: &Reader,
) -> Result<Gathered, Response> {
    let mut partials = Vec::new();
    let (answers, late) = fan_out(cluster, engine, &mut plan, request, reader).await?;
    for answer in answers {
        if let ShardAnswer::Search(mut shards) = answer {
            partials.append(&mut shards);
        }
    }
    Ok(Gathered {
        partials,
        metas: plan.metas,
        failed: plan.failed,
        late,
    })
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
    crate::search::pit::no_slice(&parsed, index).map_err(OpenSearchError::from)?;
    let only = preference.only();
    // Rollups run on one node, over its primaries.
    let one_node = engine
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
    let mut plan = plan(cluster, engine, index, &only, &pick).map_err(OpenSearchError::from)?;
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
    // The cluster state may name this node for a shard a moment before it holds it.
    let all_here = plan.is_held_by(engine, &cluster.local.id);
    if all_here || one_node {
        if !all_here {
            return Err(OpenSearchError::illegal_argument(
                "rollup searches need every searched shard on the coordinating node in this \
                 version (ADR 0022)",
            )
            .into());
        }
        let (engine, index, raw) = (Arc::clone(engine), index.to_owned(), raw.to_vec());
        let (mut parsed, reader) = (parsed, reader.clone());
        return searching(move || {
            let searched = crate::search::Searched {
                index: &index,
                reader: &reader,
                only: &only,
            };
            crate::search::answer(&engine, &searched, &mut parsed, &raw, size)
        })
        .await
        .map_err(Response::from);
    }
    let (collapse, aggs) = (parsed.collapse.clone(), parsed.aggs.clone());
    let left = Left::to_show(parsed.timeout);
    let gathered = gather_planned(cluster, engine, plan, &request, reader).await?;
    let mut body = reduce(gathered, parsed).await?;
    super::collapse::expand(
        (cluster, engine, reader),
        (index, raw),
        (collapse, &left),
        &mut body,
    )
    .await?;
    super::deferred::fill(
        (cluster, engine, reader),
        (index, raw),
        (aggs, &left),
        &mut body,
    )
    .await?;
    left.show(&mut body);
    Ok(body)
}

/// The `_search` answer of the partials `gathered`, without `took`.
///
/// # Errors
///
/// `all shards failed` when no shard was searched, one that says which are missing when the search wants all, or what only the whole search can find.
pub async fn reduce(gathered: Gathered, parsed: SearchRequest) -> Result<Value, Response> {
    let Gathered {
        partials,
        metas,
        failed,
        late,
    } = gathered;
    if parsed.whole && !failed.is_empty() {
        return Err(crate::search::whole::missing(&failed));
    }
    if partials.is_empty() && !failed.is_empty() {
        return Err(all_shards_failed("query"));
    }
    let mut body = searching(move || {
        let mut result = partial::reduce(partials, &metas, &parsed)?;
        result.timed_out |= late;
        Ok(crate::search::render_result(result, parsed.size))
    })
    .await?;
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
    let mut plan = plan(cluster, engine, index, &preference.only(), &preference.copy)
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
    let shards = plan.shards();
    let mut total = 0;
    let (answers, _) = fan_out(cluster, engine, &mut plan, &request, reader).await?;
    for answer in answers {
        if let ShardAnswer::Count(count) = answer {
            total += count;
        }
    }
    let searched = shards - plan.failed.len();
    if searched == 0 && !plan.failed.is_empty() {
        return Err(all_shards_failed("query"));
    }
    Ok(json!({"count": total, "_shards": shards_with_failures(&plan.failed, searched as u64)}))
}

/// Runs `request` on each node of `plan` with its shards as `reader` may read them, this node in process: their
/// answers, and whether any stopped early.
async fn fan_out(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    plan: &mut Plan,
    request: &ShardSearch,
    reader: &Reader,
) -> Result<(Vec<ShardAnswer>, bool), Response> {
    let identity = Identity::restricted(reader);
    let answers = plan
        .ask(cluster, |member, shards| {
            let request = ShardSearch {
                shards,
                ..request.clone()
            };
            ask_node(cluster, engine, member, request, (reader, identity.clone()))
        })
        .await?;
    let late = answers.iter().any(|(_, stopped)| *stopped);
    Ok((
        answers.into_iter().map(|(answer, _)| answer).collect(),
        late,
    ))
}

/// Runs `request` on `member`: its answer, and whether it stopped early.
async fn ask_node(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    member: Member,
    request: ShardSearch,
    (reader, identity): (&Reader, Option<Identity>),
) -> Result<(ShardAnswer, bool), Response> {
    let (answer, late) = if member.id == cluster.local.id {
        let (engine, reader) = (Arc::clone(engine), reader.clone());
        listening(move || run_shards(&engine, &request, &reader))
            .await
            .map_err(|_| failed(500, "a shard search panicked".to_owned()))?
    } else {
        let (path, body) = secured::encode(request, identity);
        let body = body.map_err(|err| failed(500, err.to_string()))?;
        let headers = axum::http::HeaderMap::new();
        let reply = cluster.client.send(
            &member.transport,
            axum::http::Method::POST,
            path,
            &headers,
            Bytes::from(body),
            SHARD_TIMEOUT,
        );
        let reply = cluster
            .unless_gone(&member.id, reply)
            .await
            .map_err(|err| failed(503, err.to_string()))?;
        if !reply.status.is_success() {
            return Err(failed(
                reply.status.as_u16(),
                String::from_utf8_lossy(&reply.body).into_owned(),
            ));
        }
        let answer =
            postcard::from_bytes(&reply.body).map_err(|err| failed(500, err.to_string()))?;
        (answer, late::stopped(&reply.headers))
    };
    match answer {
        ShardAnswer::Failed { status, body } => Err(failed(status, body)),
        answer => Ok((answer, late)),
    }
}

/// The transport endpoint: the query phase of the shards a coordinating node asks for, on this node.
pub async fn shard_phase(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(request) = postcard::from_bytes::<ShardSearch>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let engine = Arc::clone(&context.engine);
    respond(move || run_shards(&engine, &request, &Reader::default())).await
}

/// A node's answer to the coordinating node, which `search` finds for as long as that node waits for it.
async fn respond(search: impl FnOnce() -> (ShardAnswer, bool) + Send + 'static) -> Response {
    match listening(search).await {
        Ok((answer, late)) => late::respond(&answer, late),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Searches (or counts on) the shards `request` names, on this node, as `reader` may read them: the answer, and
/// whether the search stopped early.
fn run_shards(engine: &Engine, request: &ShardSearch, reader: &Reader) -> (ShardAnswer, bool) {
    let wanted: HashSet<(String, u32)> = request.shards.iter().cloned().collect();
    let run = || -> Result<(ShardAnswer, bool), IndexError> {
        let (targets, filters) = engine.copy_targets(&request.index, &wanted)?;
        let restrictions = reader.restrictions(targets.iter().map(|(meta, _)| meta))?;
        let (targets, filters) = restrict::apply(targets, filters, &restrictions);
        let body = search::request::body(&request.body)?;
        if request.count {
            let query = search::request::count(body.as_ref())?;
            let count = search::count_filtered(&targets, &query, &filters)?;
            return Ok((ShardAnswer::Count(count), false));
        }
        let mut parsed = search::request::search(body.as_ref(), request.from, request.size)?;
        parsed.dfs = request.dfs;
        parsed.filters = filters;
        let (partials, late) = partial::shard_phase(&targets, &parsed)?;
        Ok((ShardAnswer::Search(partials), late))
    };
    run().unwrap_or_else(|err| {
        let error = OpenSearchError::from(err);
        let (status, body) = (error.status().as_u16(), error.body().to_string());
        (ShardAnswer::Failed { status, body }, false)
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

/// Marks an answer of a node that is gone or does not hold a shard it was asked for: another copy may answer.
#[derive(Clone, Copy)]
struct Elsewhere;

/// Whether another copy of the shards may answer where a node gave `response`.
pub(super) fn is_elsewhere(response: &Response) -> bool {
    response.extensions().get::<Elsewhere>().is_some()
}

/// A node's error, as the client gets it.
pub(super) fn failed(status: u16, body: String) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    // Without a JSON body the node was not reached, or is not ready.
    let elsewhere = status == StatusCode::SERVICE_UNAVAILABLE
        && serde_json::from_str::<Value>(&body).map_or(true, |body| {
            body["error"]["type"] == "unavailable_shards_exception"
        });
    let headers = [(
        axum::http::header::CONTENT_TYPE,
        "application/json; charset=UTF-8",
    )];
    let mut response = (status, headers, body).into_response();
    if elsewhere {
        response.extensions_mut().insert(Elsewhere);
    }
    response
}

/// OpenSearch's answer when no copy of any searched shard could be read in `phase`.
pub(super) fn all_shards_failed(phase: &str) -> Response {
    let body = json!({
        "error": {
            "root_cause": [],
            "type": "search_phase_execution_exception",
            "reason": "all shards failed",
            "phase": phase,
            "grouped": true,
            "failed_shards": [],
        },
        "status": 503,
    });
    failed(503, body.to_string())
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

#[cfg(test)]
mod tests;
