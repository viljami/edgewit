//! Point in time (ADR 0034): `POST /{index}/_search/point_in_time` pins the searchers of the moment, a search with
//! `pit` reads them instead of the last refresh, and `DELETE /_search/point_in_time` frees them.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/point-in-time-api/>

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    search::{self, pinned, request::SearchRequest},
};
use serde_json::{Value, json};

use super::scroll::Holders;
use crate::{
    cluster::Cluster,
    contexts::{self, Context, Contexts, limits::Kind},
    error::OpenSearchError,
    indices::blocking,
    params,
    preference::Preference,
    render,
    security::{
        Caller, DELETE_PIT, SEARCH,
        bodies::allow_on,
        restrictions::{self, Reader},
    },
};

/// The parameters of `POST /{index}/_search/point_in_time`.
const CREATE_PARAMS: &[&str] = &[
    "keep_alive",
    "preference",
    "routing",
    "expand_wildcards",
    "allow_partial_pit_creation",
];

/// Where points in time are freed by their ids.
pub(crate) const PATH: &str = "/_search/point_in_time";

/// Handles `POST /{index}/_search/point_in_time?keep_alive=`.
///
/// # Errors
///
/// 400 without a keep-alive or with one over a day, 404 for a missing index, 429 when too many are open.
#[utoipa::path(
    post,
    path = "/{index}/_search/point_in_time",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`pit_id`, `_shards` and `creation_time`."))
)]
pub async fn create(
    State(engine): State<Arc<Engine>>,
    State(contexts): State<Arc<Contexts>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, CREATE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let Some(keep) = params::last(&query, "keep_alive") else {
        return Err(
            OpenSearchError::from(IndexError::validation("keep alive not specified")).into(),
        );
    };
    let keep_alive = super::scroll::keep_alive(keep, "keep_alive", Kind::Pit, |error| error)?;
    let preference = Preference::parse(&query).map_err(OpenSearchError::from)?;
    if let Some(cluster) = cluster {
        let at = (&cluster, &engine);
        let body = crate::cluster::pit::create(at, &index, keep_alive, &preference).await?;
        return Ok(render::json(&body, pretty));
    }
    let body = blocking(move || {
        let (targets, filters) = engine.search_targets(&index)?;
        let targets = preference.only().searched(&engine, &index, targets)?;
        let context = Context::open(targets, filters, keep_alive, None);
        let shards = context.targets.len();
        let created = context.created;
        let id = contexts
            .insert(context)
            .map_err(|error| error.on_shard(&index).with_metadata("phase", "create_pit"))?;
        Ok(json!({"pit_id": id, "_shards": super::shards(shards), "creation_time": created}))
    })
    .await?;
    Ok(render::json(&body, pretty))
}

/// The `pit` of a search body, taken out of it: its id and keep-alive.
///
/// # Errors
///
/// A 400 for a body that is not JSON or a `pit` without an `id`.
pub(crate) fn take(
    body: &Bytes,
) -> Result<Option<(Bytes, String, Option<String>)>, OpenSearchError> {
    if !body.windows(5).any(|window| window == b"\"pit\"") {
        return Ok(None);
    }
    let Ok(Value::Object(mut object)) = serde_json::from_slice::<Value>(body) else {
        return Ok(None);
    };
    let Some(pit) = object.remove("pit") else {
        return Ok(None);
    };
    let Some(id) = pit.get("id").and_then(Value::as_str) else {
        return Err(IndexError::parse("[pit] requires [id]").into());
    };
    let keep = pit
        .get("keep_alive")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let rest = serde_json::to_vec(&Value::Object(object)).unwrap_or_default();
    Ok(Some((Bytes::from(rest), id.to_owned(), keep)))
}

/// Runs `parsed` on the point in time `id`, renewing its keep-alive, and answers the result with `pit_id`: what its
/// `reader` may see of it, whoever opened it (ADR 0243).
pub(super) async fn search_in(
    Holders {
        contexts,
        engine,
        cluster,
        ..
    }: Holders,
    (id, keep): (String, Option<String>),
    mut parsed: SearchRequest,
    (raw, reader): (&[u8], &Reader),
) -> Result<Value, Response> {
    let mistakes = shard_doc(&parsed, true);
    if !mistakes.is_empty() {
        return Err(OpenSearchError::from(IndexError::validations(&mistakes)).into());
    }
    let number = contexts::pit_id(&id).map_err(OpenSearchError::from)?;
    let keep_alive = keep
        .map(|value| {
            let index = contexts
                .touch(number, None)
                .and_then(|context| context.indices().into_iter().next().map(str::to_owned));
            super::scroll::keep_alive(&value, "keep_alive", Kind::Pit, |error| match index {
                Some(index) => error.on_shard(&index),
                None => error,
            })
        })
        .transpose()?;
    let Some(context) = contexts.touch(number, keep_alive) else {
        return Err(OpenSearchError::from(contexts::missing(number)).into());
    };
    if let Some(subject) = reader.subject() {
        allow_on(engine.catalog(), subject, SEARCH, context.indices())
            .map_err(OpenSearchError::from)?;
    }
    if let (Some(cluster), Some(_)) = (&cluster, &context.held) {
        let searched = (parsed, raw, reader);
        let pit = (cluster, &engine);
        let mut body =
            crate::cluster::pit::search(pit, number, context, searched, keep_alive).await?;
        body["pit_id"] = Value::String(id);
        return Ok(body);
    }
    let shown = restrictions::apply(reader, context.targets, context.filters);
    let (targets, filters) = shown.map_err(OpenSearchError::from)?;
    restrictions::refuse_unsafe(targets.iter().map(|(meta, _)| meta), raw)
        .map_err(OpenSearchError::from)?;
    parsed.asked = super::asked(&targets, raw);
    super::searching(move || {
        parsed.filters = filters;
        parsed.narrow.resolve(engine.catalog())?;
        let result = pinned::with(&context.pins, || search::search(&targets, &parsed))?;
        let mut body = super::render_result(result);
        body["pit_id"] = Value::String(id);
        Ok(body)
    })
    .await
    .map_err(Response::from)
}

/// Handles `GET /_search/point_in_time/_all`: every open point in time.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_search/point_in_time/_all",
    responses((status = 200, description = "`pits`: each one's `pit_id`, `creation_time` and `keep_alive`."))
)]
pub async fn list(
    State(contexts): State<Arc<Contexts>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let pits: Vec<Value> = contexts
        .pits()
        .into_iter()
        .map(|(id, context)| {
            json!({
                "pit_id": id,
                "creation_time": context.created,
                "keep_alive": u64::try_from(context.keep_alive.as_millis()).unwrap_or(u64::MAX),
            })
        })
        .collect();
    Ok(render::json(&json!({"pits": pits}), pretty))
}

/// Handles `DELETE /_search/point_in_time`: frees the points in time `pit_id` names.
///
/// # Errors
///
/// 400 when none is named or an id does not parse, 403 when the user may free points in time neither of the cluster
/// nor of the indices of one of these.
#[utoipa::path(
    delete,
    path = "/_search/point_in_time",
    responses((status = 200, description = "`pits`: each one's `pit_id` and `successful`."))
)]
pub async fn delete(
    State(held): State<Holders>,
    caller: Option<Extension<Caller>>,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = render::is_pretty(&query)?;
    let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let ids: Vec<String> = match parsed.get("pit_id") {
        Some(Value::String(id)) => vec![id.clone()],
        Some(Value::Array(ids)) => ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    if ids.is_empty() {
        return Err(OpenSearchError::from(IndexError::validation("no pit ids specified")).into());
    }
    let numbers = ids
        .iter()
        .map(|id| contexts::pit_id(id))
        .collect::<Result<Vec<u64>, IndexError>>()
        .map_err(OpenSearchError::from)?;
    if let Some(subject) = Reader::new(caller.as_deref()).subject()
        && !subject.privileges.allows_cluster(DELETE_PIT)
    {
        for context in numbers
            .iter()
            .filter_map(|number| held.contexts.get(*number))
        {
            allow_on(
                held.engine.catalog(),
                subject,
                DELETE_PIT,
                context.indices(),
            )
            .map_err(OpenSearchError::from)?;
        }
    }
    for number in numbers {
        if let Some(context) = held.contexts.remove(number) {
            free(&held, &context).await;
        }
    }
    let pits: Vec<Value> = ids
        .into_iter()
        .map(|id| json!({"successful": true, "pit_id": id}))
        .collect();
    Ok(render::json(&json!({"pits": pits}), pretty))
}

/// Handles `DELETE /_search/point_in_time/_all`.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    delete,
    path = "/_search/point_in_time/_all",
    responses((status = 200, description = "`pits`: each one's `pit_id` and `successful`."))
)]
pub async fn delete_all(
    State(held): State<Holders>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let mut pits = Vec::new();
    for (id, context) in held.contexts.remove_all(false, None) {
        free(&held, &context).await;
        pits.push(json!({"successful": true, "pit_id": id}));
    }
    Ok(render::json(&json!({"pits": pits}), pretty))
}

/// OpenSearch's refusals of a search on `index` that is of neither a scroll nor a point in time.
///
/// # Errors
///
/// A 400 when `parsed` sorts by `_shard_doc`, and a `search_exception` on `index` when it has a `slice`.
pub(crate) fn outside(parsed: &SearchRequest, index: &str) -> Result<(), IndexError> {
    let mistakes = shard_doc(parsed, false);
    if !mistakes.is_empty() {
        return Err(IndexError::validations(&mistakes));
    }
    if parsed.slice.is_none() {
        return Ok(());
    }
    Err(IndexError::of(
        edgewit_core::error::ErrorKind::SearchException,
        "`slice` cannot be used outside of a scroll context or PIT context",
    )
    .on_shard(index))
}

/// What OpenSearch does not allow about `_shard_doc` in the `sort` of a search, by whether it reads a point in time.
pub(super) fn shard_doc(parsed: &SearchRequest, is_pinned: bool) -> Vec<String> {
    let named = parsed.sort.iter().filter(|key| key.field == "_shard_doc");
    let count = named.count();
    [
        (
            count > 0 && !is_pinned,
            "_shard_doc is only supported with point-in-time (PIT). Add a PIT or remove _shard_doc.",
        ),
        (
            count > 1,
            "duplicate _shard_doc sort detected. Specify it at most once.",
        ),
    ]
    .into_iter()
    .filter(|(wrong, _)| *wrong)
    .map(|(_, mistake)| mistake.to_owned())
    .collect()
}

/// Frees the parts on the nodes of a cluster that `context` holds, if any.
async fn free(held: &Holders, context: &Context) {
    if let (Some(cluster), Some(parts)) = (&held.cluster, &context.held) {
        crate::cluster::parts::free(cluster, &held.engine, parts).await;
    }
}

/// Answers `[indices] cannot be used with point in time` for a `pit` search on an index path.
#[must_use]
pub(crate) fn on_index_path() -> OpenSearchError {
    IndexError::validation("[indices] cannot be used with point in time").into()
}
