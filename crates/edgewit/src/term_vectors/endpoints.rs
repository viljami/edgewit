//! The endpoints of `_termvectors` and `_mtermvectors`. One that names no document in its path answers with what was read,
//! for [`super::layer`] to ask for.

use std::{io, sync::Arc};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::IndexError,
    if_version::IfVersion,
    json_tree::Node,
    restrict, search,
    shard::Shard,
    store::StoredDoc,
    term_vectors::{self, ONLY_ASKED, Request, request::several},
};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{Params, Read};
use crate::{
    documents::wanted::{self, check_preference},
    error::OpenSearchError,
    indices::blocking,
    params, render,
    security::{
        Caller,
        restrictions::{self, Reader},
    },
};

const PARAMS: &[&str] = &[
    "field_statistics",
    "fieldStatistics",
    "fields",
    "offsets",
    "payloads",
    "positions",
    "preference",
    "realtime",
    "routing",
    "term_statistics",
    "termStatistics",
    "version",
    "version_type",
];

/// Those of `_mtermvectors`.
const PARAMS_OF_SEVERAL: &[&str] = &[
    "field_statistics",
    "fieldStatistics",
    "fields",
    "ids",
    "offsets",
    "payloads",
    "positions",
    "preference",
    "realtime",
    "routing",
    "term_statistics",
    "termStatistics",
    "version",
    "version_type",
];

/// Handles `GET /{index}/_termvectors/{id}`: the words of a document, and where they stand.
///
/// # Errors
///
/// 400 for a request OpenSearch refuses, 404 for a missing index, 409 for another `version`.
#[utoipa::path(
    get,
    path = "/{index}/_termvectors/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "`term_vectors`: the words of each field.", content_type = "application/json"))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    of_document((engine, reader), (index, id), &uri, &query, &body).await
}

/// Handles `POST /{index}/_termvectors/{id}`, the same as `GET`.
///
/// # Errors
///
/// As `GET /{index}/_termvectors/{id}`.
#[utoipa::path(
    post,
    path = "/{index}/_termvectors/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "`term_vectors`: the words of each field.", content_type = "application/json"))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    of_document((engine, reader), (index, id), &uri, &query, &body).await
}

/// Handles `GET /{index}/_termvectors`: the words of the document that the body names or has.
///
/// # Errors
///
/// As `GET /{index}/_termvectors/{id}`.
#[utoipa::path(
    get,
    path = "/{index}/_termvectors",
    params(("index" = String, Path, description = "The index.")),
    responses((status = 200, description = "`term_vectors`: the words of each field.", content_type = "application/json"))
)]
pub async fn get_named(
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    named_in_body(index, &uri, &query, &body)
}

/// Handles `POST /{index}/_termvectors`, the same as `GET`.
///
/// # Errors
///
/// As `GET /{index}/_termvectors`.
#[utoipa::path(
    post,
    path = "/{index}/_termvectors",
    params(("index" = String, Path, description = "The index.")),
    responses((status = 200, description = "`term_vectors`: the words of each field.", content_type = "application/json"))
)]
pub async fn post_named(
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    named_in_body(index, &uri, &query, &body)
}

/// Handles `GET /_mtermvectors`: the words of several documents.
///
/// # Errors
///
/// 400 for a request OpenSearch refuses whole. A document that fails has its error at its place in `docs`.
#[utoipa::path(
    get,
    path = "/_mtermvectors",
    responses((status = 200, description = "`docs`: the words of each document, or its error.", content_type = "application/json"))
)]
pub async fn get_several(
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    of_several(None, &uri, &query, &body)
}

/// Handles `POST /_mtermvectors`, the same as `GET`.
///
/// # Errors
///
/// As `GET /_mtermvectors`.
#[utoipa::path(
    post,
    path = "/_mtermvectors",
    responses((status = 200, description = "`docs`: the words of each document, or its error.", content_type = "application/json"))
)]
pub async fn post_several(
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    of_several(None, &uri, &query, &body)
}

/// Handles `GET /{index}/_mtermvectors`: `{index}` is that of the documents that name none.
///
/// # Errors
///
/// As `GET /_mtermvectors`.
#[utoipa::path(
    get,
    path = "/{index}/_mtermvectors",
    params(("index" = String, Path, description = "The index of the documents that name none.")),
    responses((status = 200, description = "`docs`: the words of each document, or its error.", content_type = "application/json"))
)]
pub async fn get_several_in(
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    of_several(Some(index), &uri, &query, &body)
}

/// Handles `POST /{index}/_mtermvectors`, the same as `GET`.
///
/// # Errors
///
/// As `GET /_mtermvectors`.
#[utoipa::path(
    post,
    path = "/{index}/_mtermvectors",
    params(("index" = String, Path, description = "The index of the documents that name none.")),
    responses((status = 200, description = "`docs`: the words of each document, or its error.", content_type = "application/json"))
)]
pub async fn post_several_in(
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    of_several(Some(index), &uri, &query, &body)
}

async fn of_document(
    (engine, reader): (Arc<Engine>, Reader),
    (index, id): (String, String),
    uri: &Uri,
    query: &Params,
    body: &[u8],
) -> Result<Response, Response> {
    let started = Instant::now();
    params::check(uri, query, PARAMS)?;
    let is_pretty = render::is_pretty(query)?;
    let is_realtime = params::boolean(query, "realtime")?.unwrap_or(true);
    let named = Request {
        index: Some(index.clone()),
        // The layer asks for a document that is only in the request under this id.
        id: Some(id.clone()).filter(|id| id != ONLY_ASKED),
        ..Request::default()
    };
    let mut request = read(named, query, body)?;
    if request.asked.document.is_none() {
        request.id.get_or_insert_with(|| id.clone());
        if request.id.as_ref() != Some(&id) || request.index.as_ref() != Some(&index) {
            let reason = "failed to parse term vectors request. the body names another document than the path";
            return Err(OpenSearchError::from(IndexError::parse(reason)).into_response());
        }
    }
    let expected = version(&request)?;
    let answer = blocking(move || {
        let target = engine.read_index_routed(&index, &id, request.routing.as_deref())?;
        let target = reader.seen(target)?;
        let (meta, shard) = &target;
        let asked = &request.asked;
        if asked.counts.of_words && meta.role().is_some() {
            // Of all documents, they tell which words the hidden ones have.
            let refused = restrictions::of_hidden("[term_statistics]", meta);
            return Err(IndexError::security(refused));
        }
        if let Some(document) = &asked.document {
            let source = Value::Object(document.clone()).to_string();
            let words = term_vectors::of((meta, shard), asked, (ONLY_ASKED, &source))?;
            return Ok(
                json!({"_index": meta.name, "_version": 0, "found": true, "term_vectors": words}),
            );
        }
        let document = find(shard, &id, is_realtime)?;
        let is_hidden = Reader::hides(&target, &id)?;
        let Some(document) = document.filter(|_| !is_hidden) else {
            return Ok(json!({"_index": meta.name, "_id": id, "_version": 0, "found": false}));
        };
        expected.check(meta, &id, document.version)?;
        let source = seen(meta, document.source)?;
        let words = term_vectors::of((meta, shard), asked, (&id, &source))?;
        Ok(json!({
            "_index": meta.name, "_id": id, "_version": document.version, "found": true, "term_vectors": words,
        }))
    })
    .await;
    let mut answer = answer?;
    let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    answer["took"] = took.into();
    Ok(render::json(&answer, is_pretty))
}

/// Document `id` of `shard`. A write that no refresh has shown yet is refreshed, as in OpenSearch, so that the counts of
/// the index have it too.
fn find(shard: &Shard, id: &str, is_realtime: bool) -> Result<Option<StoredDoc>, IndexError> {
    let since = Instant::now();
    let refreshed = shard.get_refreshed(id)?.map(|(document, _)| document);
    if !is_realtime {
        shard.counters.got(refreshed.is_some(), since.elapsed());
        return Ok(refreshed);
    }
    let document = shard.get_shown(id)?.map(|(document, _)| document);
    shard.counters.got(document.is_some(), since.elapsed());
    let seq_no = |document: &Option<StoredDoc>| document.as_ref().map(|document| document.seq_no);
    if seq_no(&document) != seq_no(&refreshed) {
        shard.refresh_asked()?;
    }
    Ok(document)
}

fn named_in_body(
    index: String,
    uri: &Uri,
    query: &Params,
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    render::is_pretty(query)?;
    let named = Request {
        index: Some(index),
        ..Request::default()
    };
    let request = read(named, query, body)?;
    request.validate().map_err(OpenSearchError::from)?;
    version(&request)?;
    Ok(taken(Read::One(Box::new(request))))
}

fn of_several(
    index: Option<String>,
    uri: &Uri,
    query: &Params,
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS_OF_SEVERAL)?;
    render::is_pretty(query)?;
    let mut parameters = Request {
        index,
        ..Request::default()
    };
    from_url(&mut parameters, query)?;
    let ids = params::last(query, "ids").unwrap_or_default();
    let ids = ids
        .split(',')
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let body = parsed(body).map_err(OpenSearchError::from)?;
    let requests = several(parameters, ids, body.as_ref()).map_err(OpenSearchError::from)?;
    for request in &requests {
        version(request)?;
    }
    Ok(taken(Read::Several(requests)))
}

/// The answer that [`super::layer`] takes `read` from.
fn taken(read: Read) -> Response {
    let mut answer = StatusCode::OK.into_response();
    answer.extensions_mut().insert(read);
    answer
}

fn parsed(body: &[u8]) -> Result<Option<Node>, IndexError> {
    search::request::body(body)
}

/// `request` with what `body` and then the URL ask.
fn read(mut request: Request, query: &Params, body: &[u8]) -> Result<Request, OpenSearchError> {
    if let Some(body) = parsed(body)? {
        request.read(&body)?;
    }
    from_url(&mut request, query)?;
    Ok(request)
}

fn from_url(request: &mut Request, query: &Params) -> Result<(), OpenSearchError> {
    check_preference(query)?;
    params::boolean(query, "realtime")?;
    let asked = &mut request.asked;
    if let Some(names) = params::last(query, "fields") {
        let fields = asked.fields.get_or_insert_default();
        for name in names.split(',') {
            let name: String = name.chars().filter(|c| !c.is_whitespace()).collect();
            if !name.is_empty() && !fields.contains(&name) {
                fields.push(name);
            }
        }
    }
    asked.fields = asked.fields.take().filter(|fields| !fields.is_empty());
    for (name, slot) in [
        ("offsets", &mut asked.places.offsets),
        ("positions", &mut asked.places.positions),
        ("payloads", &mut asked.places.payloads),
        ("termStatistics", &mut asked.counts.of_words),
        ("fieldStatistics", &mut asked.counts.of_fields),
    ] {
        *slot = params::boolean(query, name)?.unwrap_or(*slot);
    }
    for (name, slot) in [
        ("term_statistics", &mut asked.counts.of_words),
        ("field_statistics", &mut asked.counts.of_fields),
    ] {
        *slot = params::boolean(query, name)?.unwrap_or(*slot);
    }
    // For one document it counts in the URL alone.
    request.routing = crate::documents::read::routing(query);
    // They are read once here for their errors, and as text for the request that the layer sends.
    wanted::version(query)?;
    if let Some(version) = params::last(query, "version") {
        request.version = version.parse().ok();
    }
    if let Some(kind) = params::last(query, "version_type") {
        request.version_type = Some(kind.to_owned());
    }
    Ok(())
}

/// The version that `request` expects.
fn version(request: &Request) -> Result<IfVersion, OpenSearchError> {
    let mut expected = IfVersion::default();
    if let Some(version) = request.version {
        expected.set_version(version);
    }
    if let Some(kind) = &request.version_type {
        expected.set_type(kind)?;
    }
    Ok(expected)
}

/// The text of `source`, a document of `meta`, with only the fields that requests see and those that are stored, as its reader
/// sees them.
fn seen(meta: &IndexMeta, source: String) -> Result<String, IndexError> {
    let of_reader = |source: String| {
        let seen = restrict::source(meta, source.as_bytes());
        String::from_utf8_lossy(&seen).into_owned()
    };
    let shown = &meta.mappings.source;
    if shown.is_whole() {
        return Ok(of_reader(source));
    }
    let document = serde_json::from_str(&source).map_err(io::Error::other)?;
    let source = Value::Object(shown.with_stored(document, &meta.mappings));
    Ok(of_reader(source.to_string()))
}
