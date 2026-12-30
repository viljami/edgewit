//! Pull-based ingestion (ADR 0490): indices that read their documents from a stream, and the APIs that pause and resume
//! them and tell where they are.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/pull-based-ingestion/>

mod batch;
mod kinesis;
mod reader;
pub mod readers;
mod reset;
mod source;
mod status;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{catalog::IndexMeta, engine::Engine, error::IndexError, settings::Level};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

pub(crate) use self::status::Seen;
use self::{reset::Reset, status::Told};
use crate::{
    cat::paged::page::{Of, Page},
    cluster::{
        Cluster,
        ingestion::{ask, holder},
    },
    documented,
    error::OpenSearchError,
    index_options::{Closed, OPTIONS, available_or_none},
    indices::{blocking, reject_path},
    node::Node,
    params, render,
    state::AppState,
};

const TIMES: &[&str] = &["timeout", "cluster_manager_timeout", "master_timeout"];
const STATE: &[&str] = &["shards", "size", "next_token", "sort", "timeout"];

/// What OpenSearch says of the shard of an index that reads no stream.
const NONE: &str =
    "Unable to retrieve ingestion state as the shard does not have ingestion enabled.";

/// What the shards that read are at, and on which node, by index uuid and number.
type AllSeen = BTreeMap<(String, u32), (Seen, String)>;

type Params = Query<Vec<(String, String)>>;

/// Adds the routes of ingestion to `router`.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(pause)))
        .routes(documented(&[Method::POST], routes!(resume)))
        .routes(documented(&[Method::GET], routes!(state)))
}

/// Handles `POST /{index}/ingestion/_pause`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index.
#[utoipa::path(
    post,
    path = "/{index}/ingestion/_pause",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The indices read no further. `failures` names those that read no stream."))
)]
pub async fn pause(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    tell((engine, node, cluster), &index, (&uri, &query), None).await
}

/// Handles `POST /{index}/ingestion/_resume`, whose body may say where shards go on from.
///
/// # Errors
///
/// 400 for a bad parameter or body, 404 for a missing index.
#[utoipa::path(
    post,
    path = "/{index}/ingestion/_resume",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The indices read on. `failures` names the shards that could not be told."))
)]
pub async fn resume(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let resets = reset::parse(&body).map_err(OpenSearchError::from)?;
    tell(
        (engine, node, cluster),
        &index,
        (&uri, &query),
        Some(resets),
    )
    .await
}

/// Pauses the indices `expr` names, or with `resets` resumes them.
async fn tell(
    (engine, node, cluster): (Arc<Engine>, Arc<Node>, Option<Arc<Cluster>>),
    expr: &str,
    (uri, query): (&Uri, &[(String, String)]),
    resets: Option<Vec<Reset>>,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), expr)?;
    params::check(uri, query, &[OPTIONS, TIMES].concat())?;
    for name in TIMES {
        params::time_value(query, name)?;
    }
    let pretty = render::is_pretty(query)?;
    let expr = available_or_none(engine.catalog(), query, expr, Closed::Kept)?;
    let named = Arc::clone(&engine);
    let metas = blocking(move || self::named(&named, &expr, Level::MetadataWrite)).await?;
    let seen = match &resets {
        Some(resets) if !resets.is_empty() => ask(&node, cluster.as_deref(), &uuids(&metas)).await,
        _ => AllSeen::new(),
    };
    let body = blocking(move || {
        let mut failures: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for meta in &metas {
            let failed = failed(&seen, meta, resets.as_deref().unwrap_or_default());
            if !failed.is_empty() {
                failures.insert(meta.name.clone(), failed);
            }
        }
        let all = metas.iter().map(|meta| meta.name.clone());
        let told: Vec<String> = all.filter(|name| !failures.contains_key(name)).collect();
        match &resets {
            None => engine.pause_ingestion(&told)?,
            Some(resets) => engine.resume_ingestion(&told, &reset::places(resets))?,
        }
        node.ingestion.wake();
        let mut body = json!({
            "acknowledged": true,
            "shards_acknowledged": failures.is_empty() && !metas.is_empty(),
        });
        if !failures.is_empty() {
            body["failures"] = json!(failures);
        }
        Ok(body)
    })
    .await?;
    Ok(render::json(&body, pretty))
}

fn uuids(metas: &[IndexMeta]) -> Vec<String> {
    let reading = metas.iter().filter(|meta| meta.settings.ingestion.is_on());
    reading.map(|meta| meta.uuid.clone()).collect()
}

/// The indices that `expr` names, once none has a block that refuses `level`.
fn named(engine: &Engine, expr: &str, level: Level) -> Result<Vec<IndexMeta>, IndexError> {
    let catalog = engine.catalog();
    let names = catalog.resolve_for(expr, level)?;
    Ok(names.iter().filter_map(|name| catalog.get(name)).collect())
}

/// The shards of `meta` that cannot be told to pause, or to go on from where `resets` say.
fn failed(seen: &AllSeen, meta: &IndexMeta, resets: &[Reset]) -> Vec<Value> {
    let reads = meta.settings.ingestion.is_on() && !meta.closed;
    let shards = (0..meta.settings.number_of_shards).filter_map(|number| {
        let why = if reads {
            let reset = Reset::of(resets, number)?;
            let seen = seen.get(&(meta.uuid.clone(), number));
            refusal(seen.map(|(seen, _)| seen), meta, reset)?
        } else {
            format!("OpenSearchException[{NONE}]")
        };
        Some(json!({
            "shard": number,
            "error": format!(
                "BroadcastShardOperationFailedException[operation indices:admin/ingestion/updateState failed]; \
                 nested: {why}; "
            ),
        }))
    });
    shards.collect()
}

/// Why a shard of `meta` whose reader is `seen` cannot go on from where `reset` says.
fn refusal(seen: Option<&Seen>, meta: &IndexMeta, reset: &Reset) -> Option<String> {
    let illegal = |why: &str| Some(format!("IllegalStateException[{why}]"));
    let Some(seen) = seen.filter(|seen| seen.position.is_some()) else {
        return illegal("Consumer is not yet initialized");
    };
    if !meta.ingestion_paused && !seen.is_stuck {
        return illegal("Cannot reset consumer when poller is not paused");
    }
    if !reset.fits(&meta.settings.ingestion) {
        return Some(format!(
            "OpenSearchException[Failed to reset stream poller]; nested: NumberFormatException[For input string: \
             \"{}\"]",
            reset.value()
        ));
    }
    None
}

/// Handles `GET /{index}/ingestion/_state`.
///
/// # Errors
///
/// 400 for a bad parameter or a closed index, 404 for a missing one.
#[utoipa::path(
    get,
    path = "/{index}/ingestion/_state",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`ingestion_state`: what the shards of each index are at."))
)]
pub async fn state(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(&uri, &query, &[OPTIONS, STATE].concat())?;
    let pretty = render::is_pretty(&query)?;
    let shards = asked(&query)?;
    params::time_value(&query, "timeout")?;
    let page = Page::read(Of::Streams, &query)?;
    let given: Vec<String> = index.split(',').map(str::to_owned).collect();
    let once: BTreeSet<&String> = given.iter().collect();
    if once.len() < given.len() {
        let twice = IndexError::validation("duplicate index names provided");
        return Err(OpenSearchError::from(twice).into());
    }
    let expr = available_or_none(engine.catalog(), &query, &index, Closed::LeftOut)?;
    let metas = blocking(move || {
        let metas = named(&engine, &expr, Level::MetadataRead)?;
        // Only the name of an index asks for one that reads no stream.
        let metas = metas.into_iter();
        let metas: Vec<IndexMeta> = metas
            .filter(|meta| meta.settings.ingestion.is_on() || given.contains(&meta.name))
            .collect();
        match metas.iter().find(|meta| meta.closed) {
            Some(closed) => Err(IndexError::closed(&closed.name, &closed.uuid)),
            None => Ok(metas),
        }
    })
    .await?;
    let (shards, next) = page.shards(metas, |number| {
        shards.is_empty() || shards.contains(&i64::from(number))
    })?;
    let metas: Vec<IndexMeta> = shards.iter().map(|(meta, _)| meta.clone()).collect();
    let seen = ask(&node, cluster.as_deref(), &uuids(&metas)).await;
    let at = |uuid: &str, number| {
        let cluster = cluster.as_deref();
        let primary = cluster.and_then(|cluster| holder(cluster, uuid, number));
        primary.unwrap_or_else(|| node.name.clone())
    };
    let body = states(&node, at, &seen, &shards, next.0);
    Ok(render::json(&body, pretty))
}

/// The numbers that the parameter `shards` names; none for all.
fn asked(query: &[(String, String)]) -> Result<BTreeSet<i64>, OpenSearchError> {
    let given = params::last(query, "shards").filter(|given| !["", "_all"].contains(given));
    let given = given.into_iter().flat_map(|given| given.split(','));
    given
        .map(|one| {
            let number = one.parse::<i32>().map(i64::from);
            number.map_err(|_| IndexError::number_format(one).into())
        })
        .collect()
}

/// The answer of `_state` for `shards`, before the page that `next` asks for. `at` names the node of a shard that no reader
/// was seen of yet.
fn states(
    node: &Node,
    at: impl Fn(&str, u32) -> String,
    seen: &AllSeen,
    shards: &[(IndexMeta, u32)],
    next: Option<String>,
) -> Value {
    let mut states: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let mut failures = Vec::new();
    for (meta, number) in shards {
        if !meta.settings.ingestion.is_on() {
            failures.push(json!({
                "shard": number,
                "index": meta.name,
                "status": "INTERNAL_SERVER_ERROR",
                "reason": {"type": "exception", "reason": NONE},
            }));
            continue;
        }
        let (seen, on) = match seen.get(&(meta.uuid.clone(), *number)) {
            Some((seen, on)) => (Some(seen.clone()), on.clone()),
            None => (None, at(&meta.uuid, *number)),
        };
        let told = Told {
            is_paused: meta.ingestion_paused,
            is_blocked: reader::is_blocked(node, meta),
            on_error: meta.settings.ingestion.on_error(),
        };
        let state = status::shard(*number, seen, told, &on);
        states.entry(&meta.name).or_default().push(state);
    }
    let mut body = json!({"_shards": {
        "total": shards.len(),
        "successful": shards.len() - failures.len(),
        "failed": failures.len(),
    }});
    if !failures.is_empty() {
        body["_shards"]["failures"] = failures.into();
    }
    if let Some(next) = next {
        body["next_page_token"] = next.into();
    }
    body["ingestion_state"] = json!(states);
    body
}
