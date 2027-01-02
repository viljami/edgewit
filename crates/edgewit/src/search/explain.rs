//! `GET|POST /{index}/_explain/{id}` (ADR 0045): whether one document matches a query, and how its score is
//! computed.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/explain/>

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    error::IndexError,
    search::{self, Target, hybrid::Hybrid, query::Query as Parsed},
};
use serde_json::{Value, json};

use super::url_query;
use crate::{
    documents::wanted::{Found, Shown},
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
    security::{
        Caller,
        restrictions::{self, Reader},
    },
    state::AppState,
};

const PARAMS: &[&str] = &[
    "q",
    "df",
    "default_operator",
    "analyzer",
    "analyze_wildcard",
    "lenient",
    "preference",
    "routing",
    "stored_fields",
    "_source",
    "_source_excludes",
    "_source_includes",
];

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /{index}/_explain/{id}`.
///
/// # Errors
///
/// 400 without a query, for a query that does not parse or build, for an unrecognized parameter and in a cluster;
/// 404 for a missing index, and with `matched: false` for a missing document.
#[utoipa::path(
    get,
    path = "/{index}/_explain/{id}",
    params(("index" = String, Path, description = "The index, or an alias of one index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "`matched`, and the explanation of the document's score."))
)]
pub async fn get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    answer(state, reader, (index, id), &uri, &query, body).await
}

/// Handles `POST /{index}/_explain/{id}`, as `GET`.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    post,
    path = "/{index}/_explain/{id}",
    params(("index" = String, Path, description = "The index, or an alias of one index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "`matched`, and the explanation of the document's score."))
)]
pub async fn post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    answer(state, reader, (index, id), &uri, &query, body).await
}

async fn answer(
    state: AppState,
    reader: Reader,
    (index, id): (String, String),
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
) -> Result<Response, Response> {
    let has_body = !body.iter().all(u8::is_ascii_whitespace);
    let known = [&["q"], &*url_query::known(query, PARAMS, has_body)].concat();
    params::check(uri, query, &known)?;
    let pretty = render::is_pretty(query)?;
    // In a cluster the request reaches the node holding the document's shard (ADR 0091).
    // A body's query wins over `q`, as OpenSearch reads `q` only without one.
    let body = if has_body {
        body
    } else {
        url_query::apply(query, body)?
    };
    let (parsed, hybrid) = parse(&body).map_err(OpenSearchError::from)?;
    let engine = state.engine;
    let routing = crate::documents::read::routing(query);
    let shown = Shown::beside(query).map_err(OpenSearchError::from)?;
    let (name, explained) = blocking(move || {
        // As in OpenSearch, the routing of an alias does not count here.
        let name = engine.catalog().single_index(&index)?;
        let (meta, shard) = engine.read_index_routed(&name, &id, routing.as_deref())?;
        // The query of a role is not for its users to read.
        let (_, filters) = restrictions::targets_to_show(&engine, &reader, &index)?;
        let target = (meta, shard);
        let seen = reader.seen(target.clone())?;
        let (meta, shard) = &seen;
        let explained = match hybrid {
            Some(hybrid) => search::explain::hybrid(meta, shard, &hybrid, &filters, &id)?,
            None => search::explain::explain(meta, shard, &parsed, &filters, &id)?,
        };
        let is_hidden = Reader::hides(&seen, &id)?;
        let explained = match explained.filter(|_| !is_hidden) {
            Some((matched, explanation)) => {
                let mut answer = json!({"matched": matched, "explanation": explanation});
                if let Some(shown) = shown {
                    answer["get"] = part(&reader, &target, &id, &shown)?;
                }
                Some(answer)
            }
            None => None,
        };
        Ok(((target.0.name, id), explained))
    })
    .await?;
    let (index, id) = name;
    let Some(mut answer) = explained else {
        let answer = json!({"_index": index, "_id": id, "matched": false});
        let mut response = render::json(&answer, pretty);
        *response.status_mut() = StatusCode::NOT_FOUND;
        return Err(response);
    };
    answer["_index"] = index.into();
    answer["_id"] = id.into();
    Ok(render::json(&answer, pretty))
}

/// What `shown` asks for of document `id`, as the last refresh left it.
fn part(reader: &Reader, target: &Target, id: &str, shown: &Shown) -> Result<Value, IndexError> {
    let Some(found) = reader.document(target, id, (Found::REFRESHED, shown))? else {
        return Ok(json!({"found": false}));
    };
    let mut out = json!({
        "_seq_no": found.stored.seq_no,
        "_primary_term": target.1.primary_term(),
        "found": true,
    });
    if let Some(routing) = found.stored.routing {
        out["_routing"] = routing.into();
    }
    if !found.ignored.is_empty() {
        out["_ignored"] = found.ignored.into();
    }
    if !found.fields.is_empty() {
        out["fields"] = found.fields.into();
    }
    let filter = shown.filter();
    if let (true, Some(source)) = (filter.enabled, found.source) {
        out["_source"] = filter.apply(source).into();
    }
    Ok(out)
}

/// The query of an `_explain` body: `{"query": ...}` and nothing else.
fn parse(body: &[u8]) -> Result<(Parsed, Option<Box<Hybrid>>), IndexError> {
    let node = search::request::body(body)?;
    let queried = search::request::queried("query", node.as_ref())?;
    queried.ok_or_else(|| IndexError::validation("query is missing"))
}
