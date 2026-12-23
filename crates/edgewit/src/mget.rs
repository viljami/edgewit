//! `GET` and `POST /_mget` and `/{index}/_mget`: OpenSearch's multi-get API. Each document is read in real time,
//! as `GET /{index}/_doc/{id}` reads it; a document whose index does not exist gets an error item and the others
//! are still answered. Document- and field-level security apply as they do to the get API.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/multi-get/>

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    breaker::{self, Held},
    engine::Engine,
    error::{ErrorKind, IndexError},
    search::source::SourceFilter,
};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
    security::{Caller, restrictions::Reader},
};

const PARAMS: &[&str] = &[
    "_source",
    "_source_includes",
    "_source_excludes",
    "realtime",
    "refresh",
    "preference",
    "routing",
];

/// One document to get.
struct Doc {
    index: String,
    id: String,
    source: SourceFilter,
    /// The custom `routing` of the entry, else of the URL (ADR 0097).
    routing: Option<String>,
}

/// Handles `GET /_mget`: the documents the body names, each with its `_index`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a body that is not JSON, no documents or a document without an index.
#[utoipa::path(
    get,
    path = "/_mget",
    responses((status = 200, description = "One item per document, in the body's order."))
)]
pub async fn get_all(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    answer(engine, reader, None, &uri, &query, &body).await
}

/// Handles `POST /_mget`, the same as `GET`.
///
/// # Errors
///
/// As `GET`.
#[utoipa::path(
    post,
    path = "/_mget",
    responses((status = 200, description = "One item per document, in the body's order."))
)]
pub async fn post_all(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    answer(engine, reader, None, &uri, &query, &body).await
}

/// Handles `GET /{index}/_mget`: documents of `index` by default, also as a plain `ids` list.
///
/// # Errors
///
/// As `GET /_mget`.
#[utoipa::path(
    get,
    path = "/{index}/_mget",
    params(("index" = String, Path, description = "The index of documents that name none.")),
    responses((status = 200, description = "One item per document, in the body's order."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    answer(engine, reader, Some(index), &uri, &query, &body).await
}

/// Handles `POST /{index}/_mget`, the same as `GET`.
///
/// # Errors
///
/// As `GET`.
#[utoipa::path(
    post,
    path = "/{index}/_mget",
    params(("index" = String, Path, description = "The index of documents that name none.")),
    responses((status = 200, description = "One item per document, in the body's order."))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    answer(engine, reader, Some(index), &uri, &query, &body).await
}

async fn answer(
    engine: Arc<Engine>,
    reader: Reader,
    index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    params::boolean(query, "realtime")?;
    params::boolean(query, "refresh")?;
    let default = url_source(query).map_err(OpenSearchError::from)?;
    let defaults = (&default, crate::documents::read::routing(query));
    let docs = parse(body, index.as_deref(), &defaults).map_err(OpenSearchError::from)?;
    let (items, _held) = blocking(move || {
        let mut held = Vec::new();
        let items: Vec<Value> = docs
            .iter()
            .map(|doc| item(&engine, &reader, doc, &mut held))
            .collect();
        Ok((items, held))
    })
    .await?;
    Ok(render::json(
        &json!({ "docs": Value::Array(items) }),
        pretty,
    ))
}

/// The `_source` filter the URL asks for, the default of every document.
pub(crate) fn url_source(query: &[(String, String)]) -> Result<SourceFilter, IndexError> {
    let list = |value: &str| -> Vec<String> {
        value
            .split(',')
            .filter(|pattern| !pattern.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let mut filter = match params::last(query, "_source") {
        None | Some("" | "true") => SourceFilter::default(),
        Some("false") => SourceFilter::parse(&Value::Bool(false))?,
        Some(patterns) => SourceFilter {
            includes: list(patterns),
            ..SourceFilter::default()
        },
    };
    if let Some(includes) = params::last(query, "_source_includes") {
        filter.includes = list(includes);
    }
    if let Some(excludes) = params::last(query, "_source_excludes") {
        filter.excludes = list(excludes);
    }
    Ok(filter)
}

/// The documents the body names, in its order.
/// The defaults of every document: the URL's `_source` filter and `routing`.
type Defaults<'a> = (&'a SourceFilter, Option<String>);

fn parse(body: &[u8], index: Option<&str>, defaults: &Defaults) -> Result<Vec<Doc>, IndexError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(IndexError::of(
            ErrorKind::ParseException,
            "request body or source parameter is required",
        ));
    }
    let body: Value = serde_json::from_slice(body).map_err(|err| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    let mut docs = Vec::new();
    let mut missing_index = None;
    if let Some(items) = body.get("docs").and_then(Value::as_array) {
        for (position, item) in items.iter().enumerate() {
            let Some(item) = item.as_object() else {
                return Err(IndexError::illegal_argument(
                    "docs array element should include an object",
                ));
            };
            let doc = doc(item, index, defaults)?;
            if doc.index.is_empty() && missing_index.is_none() {
                missing_index = Some(position);
            }
            docs.push(doc);
        }
    }
    if let Some(ids) = body.get("ids").and_then(Value::as_array) {
        for id in ids {
            let id = id_text(id)?;
            docs.push(Doc {
                index: index.unwrap_or_default().to_owned(),
                id,
                source: defaults.0.clone(),
                routing: defaults.1.clone(),
            });
            if index.is_none() && missing_index.is_none() {
                missing_index = Some(docs.len() - 1);
            }
        }
    }
    if docs.is_empty() {
        return Err(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            "Validation Failed: 1: no documents to get;",
        ));
    }
    if let Some(position) = missing_index {
        return Err(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            format!("Validation Failed: 1: index is missing for doc {position};"),
        ));
    }
    Ok(docs)
}

/// One entry of `docs`.
fn doc(
    item: &Map<String, Value>,
    index: Option<&str>,
    (default, routing): &Defaults,
) -> Result<Doc, IndexError> {
    let mut doc = Doc {
        index: index.unwrap_or_default().to_owned(),
        id: String::new(),
        source: (*default).clone(),
        routing: routing.clone(),
    };
    for (key, value) in item {
        match key.as_str() {
            "_index" => {
                value
                    .as_str()
                    .ok_or_else(|| IndexError::illegal_argument("_index must be a string"))?
                    .clone_into(&mut doc.index);
            }
            "_id" => doc.id = id_text(value)?,
            "_source" => doc.source = SourceFilter::parse(value)?,
            "routing" => doc.routing = Some(id_text(value)?).filter(|routing| !routing.is_empty()),
            other @ ("stored_fields" | "version" | "version_type") => {
                return Err(IndexError::illegal_argument(format!(
                    "Edgewit does not support the _mget document key [{other}]"
                )));
            }
            other => {
                return Err(IndexError::of(
                    ErrorKind::ParseException,
                    format!("failed to parse multi get request. unknown field [{other}]"),
                ));
            }
        }
    }
    if doc.id.is_empty() {
        return Err(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            "Validation Failed: 1: id is missing;",
        ));
    }
    Ok(doc)
}

fn id_text(value: &Value) -> Result<String, IndexError> {
    match value {
        Value::String(id) => Ok(id.clone()),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(IndexError::illegal_argument("ids must be strings")),
    }
}

/// The answer for one document: the document, `found: false`, or the error that kept it from being read. It counts in
/// `held` until all are sent.
fn item(engine: &Engine, reader: &Reader, doc: &Doc, held: &mut Vec<Held>) -> Value {
    let mut read = || -> Result<Value, IndexError> {
        let (meta, shard) =
            engine.read_index_routed(&doc.index, &doc.id, doc.routing.as_deref())?;
        let not_found = || json!({"_index": meta.name, "_id": doc.id, "found": false});
        let Some((stored, ignored)) = shard.get_shown(&doc.id)? else {
            return Ok(not_found());
        };
        let source: Map<String, Value> =
            serde_json::from_str(&stored.source).map_err(std::io::Error::other)?;
        let Some(source) = reader.document(&meta, &shard, &doc.id, source)? else {
            return Ok(not_found());
        };
        let mut out = json!({
            "_index": meta.name,
            "_id": doc.id,
            "_version": stored.version,
            "_seq_no": stored.seq_no,
            "_primary_term": shard.primary_term(),
        });
        if let Some(routing) = &stored.routing {
            out["_routing"] = routing.as_str().into();
        }
        let ignored = reader.fields(&meta, ignored)?;
        if !ignored.is_empty() {
            out["_ignored"] = ignored.into();
        }
        out["found"] = true.into();
        if doc.source.enabled {
            out["_source"] = Value::Object(doc.source.apply(source));
        }
        held.push(breaker::hold(breaker::size_sent(&out), "mget")?);
        Ok(out)
    };
    read().unwrap_or_else(|err| {
        json!({
            "_index": doc.index,
            "_id": doc.id,
            "error": OpenSearchError::from(err).body()["error"].take(),
        })
    })
}
