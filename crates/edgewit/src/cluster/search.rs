//! `_search`, `_count` and `_msearch` in a cluster (ADR 0022). The coordinating node finds the node of every searched
//! shard, asks each node for the query phase of its shards ([`shard_phase`], over the transport), and reduces the
//! partials with the single node's reduce (`edgewit_core::search::partial`). A shard without a live node is
//! reported as failed in `_shards`, as OpenSearch does with `allow_partial_search_results`; when every shard fails,
//! or one does and the client asked for all of them, the search fails.

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::{
    aggs::top_hits::has_deferred,
    catalog::IndexMeta,
    engine::Engine,
    error::IndexError,
    restrict::{self, mask},
    search::{
        self,
        partial::{self, ShardPartial},
        request::SearchRequest,
        statistics::{self, Statistics},
        typed_keys::{self, Names},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) use self::failed::FailedShard;
pub(super) use self::failed::{all_shards_failed, failed, not_whole};
use self::{dfs::Phase, failed::shards_with_failures, late::Left};
use super::{Cluster, route::Context};
use crate::{
    adaptive::Load,
    error::OpenSearchError,
    preference::{Only, Pick, Preference},
    search::{listening, pool, refusable, rolled_up, searching},
    security::{identity::Identity, restrictions::Reader},
    workload::admission,
};

pub mod dfs;
pub(super) mod failed;
mod kept;
pub(super) mod late;
pub(crate) mod plan;
pub mod secured;

pub(crate) use plan::{Lost, Plan, Shards, plan, plan_unread};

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
    /// `request_cache` ([`kept`]).
    #[serde(skip)]
    pub kept: Option<bool>,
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
    /// What the text of a search scores with ([`Phase::Count`]).
    Counted(Statistics),
}

/// The partials a search gathered over this cluster.
pub struct Gathered {
    pub partials: Vec<ShardPartial>,
    /// Each searched index by name, for its mappings.
    pub metas: BTreeMap<String, IndexMeta>,
    /// The shards without a copy to read.
    pub failed: Vec<FailedShard>,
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
    let nodes = (cluster, engine, reader);
    let phase = dfs::count(nodes, &plan, request).await;
    let (answers, late) = fan_out(nodes, &mut plan, request, &phase).await?;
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
    mut parsed: SearchRequest,
    raw: &[u8],
    preference: Preference,
) -> Result<Value, Response> {
    crate::search::pit::outside(&parsed, index).map_err(OpenSearchError::from)?;
    let only = preference.only();
    let rewritten = rolled_up::rewrite(engine, index, &mut parsed, raw);
    let rewritten = rewritten.map_err(OpenSearchError::from)?;
    let raw = rewritten.as_deref().unwrap_or(raw);
    let mut plan =
        plan(cluster, engine, index, &only, &preference.copy).map_err(OpenSearchError::from)?;
    secured::prepare(cluster, &mut plan, reader, raw)?;
    let request = ShardSearch {
        index: index.to_owned(),
        body: raw.to_vec(),
        from: Some(i64::try_from(parsed.from).unwrap_or(i64::MAX)),
        size: i64::try_from(parsed.size).ok(),
        dfs: parsed.dfs,
        count: false,
        shards: Vec::new(),
        kept: parsed.kept,
    };
    // The cluster state may name this node for a shard a moment before it holds it.
    let all_here = plan.is_held_by(engine, &cluster.local.id);
    // Another copy may have room for what this node would refuse.
    if all_here && !pool::node().is_full() {
        let (engine, index, raw) = (Arc::clone(engine), index.to_owned(), raw.to_vec());
        let reader = reader.clone();
        let asking = cluster.adaptive.ask(&cluster.local.id, plan.shards());
        let answer = searching(move || {
            let searched = crate::search::Searched {
                index: &index,
                reader: &reader,
                only: &only,
            };
            let search = || crate::search::answer(&engine, &searched, &mut parsed, &raw);
            let (answer, load) = measured(search)();
            answer.map(|answer| (answer, load))
        });
        let (answer, load) = answer.await.map_err(Response::from)?;
        asking.answered(Some(load));
        return Ok(answer);
    }
    let (collapse, aggs) = (parsed.collapse.clone(), parsed.aggs.clone());
    let left = Left::to_show(parsed.timeout);
    let gathered = gather_planned(cluster, engine, plan, &request, reader).await?;
    // `top_hits` finds its buckets by the names in the request, so the types come after it.
    let is_named_last = parsed.names == Names::Typed && aggs.as_deref().is_some_and(has_deferred);
    let asked = is_named_last.then(|| (parsed.clone(), gathered.metas.clone()));
    if is_named_last {
        parsed.names = Names::Plain;
    }
    let waiting = super::deferred::Waiting::of(aggs, &gathered.metas);
    let masks = mask::of(gathered.metas.values());
    let mut body = reduce(gathered, parsed).await?;
    super::collapse::expand(
        (cluster, engine, reader),
        (index, raw),
        (collapse, &masks, &left),
        &mut body,
    )
    .await?;
    super::deferred::fill(
        (cluster, engine, reader),
        (index, raw, &preference),
        (waiting, &left),
        &mut body,
    )
    .await?;
    if let Some((asked, metas)) = asked {
        let mappings = metas.values().map(|meta| &meta.mappings);
        typed_keys::name_in(&mut body, &asked, &mappings);
    }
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
        return Err(not_whole(&failed, partials.is_empty()));
    }
    if partials.is_empty() && !failed.is_empty() {
        return Err(all_shards_failed("query", &failed));
    }
    // The nodes have done their part, so this waits for its turn however many others do.
    let reduced = listening(move || {
        let mut result = partial::reduce(partials, &metas, &parsed)?;
        result.timed_out |= late;
        Ok::<_, IndexError>(crate::search::render_result(result))
    });
    let mut body = match reduced.await {
        Ok(body) => body.map_err(OpenSearchError::from)?,
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    };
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
    secured::prepare(cluster, &mut plan, reader, b"{}")?;
    let request = ShardSearch {
        index: index.to_owned(),
        body: raw.to_vec(),
        from: None,
        size: None,
        dfs: false,
        count: true,
        shards: Vec::new(),
        kept: None,
    };
    let shards = plan.shards();
    let mut total = 0;
    let (answers, _) = fan_out(
        (cluster, engine, reader),
        &mut plan,
        &request,
        &Phase::Alone,
    )
    .await?;
    for answer in answers {
        if let ShardAnswer::Count(count) = answer {
            total += count;
        }
    }
    let searched = shards - plan.failed.len();
    if searched == 0 && !plan.failed.is_empty() {
        return Err(all_shards_failed("query", &plan.failed));
    }
    Ok(json!({"count": total, "_shards": shards_with_failures(&plan.failed, searched as u64)}))
}

/// Runs `request` on each node of `plan` with its shards as `reader` may read them, this node in process: their
/// answers, and whether any stopped early.
async fn fan_out(
    (cluster, engine, reader): (&Arc<Cluster>, &Arc<Engine>, &Reader),
    plan: &mut Plan,
    request: &ShardSearch,
    phase: &Phase,
) -> Result<(Vec<ShardAnswer>, bool), Response> {
    let identity = Identity::restricted(reader);
    let answers = plan
        .ask(cluster, |member, shards| {
            let request = ShardSearch {
                shards,
                ..request.clone()
            };
            let user = (reader, identity.clone());
            ask_node(cluster, engine, member, (request, phase.clone()), user)
        })
        .await?;
    let late = answers.iter().any(|(_, stopped)| *stopped);
    Ok((
        answers.into_iter().map(|(answer, _)| answer).collect(),
        late,
    ))
}

/// Runs `phase` of `request` on `member`: its answer, and whether it stopped early.
async fn ask_node(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    member: Member,
    (request, phase): (ShardSearch, Phase),
    (reader, identity): (&Reader, Option<Identity>),
) -> Result<(ShardAnswer, bool), Response> {
    let asking = cluster.adaptive.ask(&member.id, request.shards.len());
    let (answer, late) = if member.id == cluster.local.id {
        let (engine, reader) = (Arc::clone(engine), reader.clone());
        let indices = request.index.clone();
        let search = measured(move || run_shards(&engine, &request, &phase, &reader));
        let (answer, load) = refusable(&indices, search).await.map_err(refused)?;
        asking.answered(Some(load));
        answer
    } else {
        let mut headers = admission::headers();
        kept::write(request.kept, &mut headers);
        let (path, body) = secured::encode(request, identity, phase);
        let body = body.map_err(|err| failed(500, err.to_string()))?;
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
        asking.answered(Load::read(&reply.headers));
        admission::note_cost(&member.id, &reply.headers);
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
pub async fn shard_phase(
    State(context): State<Arc<Context>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(mut request) = postcard::from_bytes::<ShardSearch>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    request.kept = kept::read(&headers);
    let engine = Arc::clone(&context.engine);
    let indices = request.index.clone();
    let search = move || run_shards(&engine, &request, &Phase::Alone, &Reader::default());
    respond(&indices, search).await
}

/// `search`, and how busy this node was with it.
fn measured<T>(search: impl FnOnce() -> T) -> impl FnOnce() -> (T, Load) {
    move || {
        let since = Instant::now();
        let found = search();
        let load = Load {
            service: since.elapsed(),
            queue: pool::node().queued(),
        };
        (found, load)
    }
}

/// A node's answer to the coordinating node, which `search` finds in `indices` for as long as that node waits for it.
async fn respond(
    indices: &str,
    search: impl FnOnce() -> (ShardAnswer, bool) + Send + 'static,
) -> Response {
    match refusable(indices, measured(search)).await {
        Ok(((answer, late), load)) => {
            let mut response = late::respond(&answer, late);
            load.write(response.headers_mut());
            response
        }
        Err(refusal) => {
            let status = refusal.status().as_u16();
            let body = refusal.body().to_string();
            late::respond(&ShardAnswer::Failed { status, body }, false)
        }
    }
}

/// This node's refusal, marked as another node's is.
pub(super) fn refused(refusal: OpenSearchError) -> Response {
    failed(refusal.status().as_u16(), refusal.body().to_string())
}

/// Searches (or counts on) the shards `request` names in this `phase`, on this node, as `reader` may read them: the answer, and
/// whether the search stopped early.
fn run_shards(
    engine: &Engine,
    request: &ShardSearch,
    phase: &Phase,
    reader: &Reader,
) -> (ShardAnswer, bool) {
    let wanted: HashSet<(String, u32)> = request.shards.iter().cloned().collect();
    let run = || -> Result<(ShardAnswer, bool), IndexError> {
        let (targets, filters) = engine.copy_targets(&request.index, &wanted)?;
        let restrictions = reader.restrictions(targets.iter().map(|(meta, _)| meta))?;
        let (targets, filters) = restrict::apply(targets, filters, &restrictions);
        let body = search::request::body_from_node(&request.body)?;
        if request.count {
            let query = search::request::count(body.as_ref())?;
            let count = search::count_filtered(&targets, &query, &filters)?;
            return Ok((ShardAnswer::Count(count), false));
        }
        let mut parsed = search::request::search(body.as_ref(), request.from, request.size)?;
        parsed.asked = crate::search::asked(&targets, &request.body);
        parsed.dfs = request.dfs;
        parsed.kept = request.kept;
        parsed.filters = filters;
        parsed.narrow.resolve(engine.catalog())?;
        match phase {
            Phase::Alone => {}
            Phase::Count => {
                let counts = statistics::of(&targets, &parsed)?;
                return Ok((ShardAnswer::Counted(counts), false));
            }
            Phase::Score(sums) => parsed.statistics = Some(Arc::clone(sums)),
        }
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
