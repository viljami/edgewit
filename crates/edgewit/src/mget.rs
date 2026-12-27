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
    if_match,
    if_version::IfVersion,
    ingest::java,
    json_tree::{self, Kind, Node},
    search::source::SourceFilter,
};
use serde_json::{Map, Value, json};

use crate::{
    documents::wanted::{self, Found, Shown},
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
    "stored_fields",
];

/// One document to get.
struct Doc {
    index: String,
    id: String,
    shown: Shown,
    version: IfVersion,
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
    let how = Found::parse(query)?;
    let shown = Shown::parse(query).map_err(OpenSearchError::from)?;
    let defaults = (shown, crate::documents::read::routing(query));
    let known = wanted::check_preference(query);
    let docs = parse(body, index.as_deref(), &defaults).map_err(OpenSearchError::from)?;
    let (items, _held) = blocking(move || {
        let mut held = Vec::new();
        let items: Vec<Value> = docs
            .iter()
            .map(|doc| item(&engine, &reader, (doc, how, &known), &mut held))
            .collect();
        Ok((items, held))
    })
    .await?;
    Ok(render::json(
        &json!({ "docs": Value::Array(items) }),
        pretty,
    ))
}

/// The defaults of every document: what the URL shows of it, and its `routing`.
type Defaults = (Shown, Option<String>);

/// The documents the body names, in its order.
fn parse(bytes: &[u8], index: Option<&str>, defaults: &Defaults) -> Result<Vec<Doc>, IndexError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(IndexError::of(
            ErrorKind::ParseException,
            "request body or source parameter is required",
        ));
    }
    let body: Value = serde_json::from_slice(bytes).map_err(|err| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    check_shape(&String::from_utf8_lossy(bytes))?;
    let mut docs = Vec::new();
    let mut missing = Vec::new();
    if let Some(items) = body.get("docs").and_then(Value::as_array) {
        for (position, item) in items.iter().enumerate() {
            let Some(item) = item.as_object() else {
                return Err(IndexError::illegal_argument(
                    "docs array element should include an object",
                ));
            };
            let doc = doc(item, index, defaults)?;
            let named = |name: &str| item.get(name).is_some_and(|value| text(value).is_some());
            if index.is_none() && !named("_index") {
                missing.push(("index", position));
            }
            if !named("_id") {
                missing.push(("id", position));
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
                shown: defaults.0.clone(),
                version: IfVersion::default(),
                routing: defaults.1.clone(),
            });
            if index.is_none() {
                missing.push(("index", docs.len() - 1));
            }
        }
    }
    if docs.is_empty() {
        return Err(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            "Validation Failed: 1: no documents to get;",
        ));
    }
    if !missing.is_empty() {
        let told = missing.iter().zip(1..);
        let told: Vec<String> = told
            .map(|((what, doc), at)| format!("{at}: {what} is missing for doc {doc};"))
            .collect();
        let told = told.concat();
        return Err(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            format!("Validation Failed: {told}"),
        ));
    }
    Ok(docs)
}

/// Refuses a body that is more than lists of `docs` and `ids`, as OpenSearch does.
fn check_shape(body: &str) -> Result<(), IndexError> {
    let node = json_tree::parse_repeated(body).map_err(IndexError::parse)?;
    let unexpected = |value: &Node, expected: &str| {
        let why = format!("unexpected token [{}], expected {expected}", value.token());
        IndexError::parsing(why, value.pos)
    };
    let fields = node.fields();
    for field in fields.ok_or_else(|| unexpected(&node, "[START_OBJECT]"))? {
        let (name, value) = (&field.name, &field.value);
        if !matches!(value.kind, Kind::Array(_)) {
            return Err(unexpected(value, "[FIELD_NAME] or [START_ARRAY]"));
        }
        if name != "docs" && name != "ids" {
            let why = format!("unknown key [{name}] for a START_ARRAY, expected [docs] or [ids]");
            return Err(IndexError::parsing(why, value.pos));
        }
    }
    Ok(())
}

/// One entry of `docs`.
fn doc(
    item: &Map<String, Value>,
    index: Option<&str>,
    (shown, routing): &Defaults,
) -> Result<Doc, IndexError> {
    let mut doc = Doc {
        index: index.unwrap_or_default().to_owned(),
        id: String::new(),
        shown: shown.clone(),
        version: IfVersion::default(),
        routing: routing.clone(),
    };
    for (key, value) in item {
        match key.as_str() {
            "_index" => doc.index = text(value).unwrap_or(doc.index),
            "_id" => doc.id = text(value).unwrap_or_default(),
            "_source" => doc.shown.source = Some(SourceFilter::of_document(value)?),
            "stored_fields" => doc.shown.stored = Some(names(value)),
            "version" => doc.version.set_version(if_match::long(value)?),
            "version_type" => doc.version.set_type(&id_text(value)?)?,
            "routing" => doc.routing = text(value).filter(|routing| !routing.is_empty()),
            other => {
                return Err(IndexError::of(
                    ErrorKind::ParseException,
                    format!("failed to parse multi get request. unknown field [{other}]"),
                ));
            }
        }
    }
    Ok(doc)
}

/// The text of `value`, or of the last value in a list; none for `null` and objects.
pub(crate) fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null | Value::Object(_) => None,
        Value::Array(items) => text(items.last()?),
        value => Some(java::to_string(value)),
    }
}

/// The names in `stored_fields`, one or a list.
fn names(value: &Value) -> Vec<String> {
    let items = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    items.iter().map(java::to_string).collect()
}

fn id_text(value: &Value) -> Result<String, IndexError> {
    match value {
        Value::String(id) => Ok(id.clone()),
        Value::Number(_) | Value::Bool(_) => Ok(java::to_string(value)),
        _ => Err(IndexError::illegal_argument(
            "ids array element should only contain ids",
        )),
    }
}

/// The answer for one document: the document, `found: false`, or the error that kept it from being read. It counts in
/// `held` until all are sent.
fn item(
    engine: &Engine,
    reader: &Reader,
    (doc, how, known): (&Doc, Found, &Result<(), IndexError>),
    held: &mut Vec<Held>,
) -> Value {
    let mut read = || -> Result<Value, IndexError> {
        if doc.id.is_empty() {
            return Err(IndexError::illegal_argument("Ids can't be empty"));
        }
        let target = engine.read_index_routed(&doc.index, &doc.id, doc.routing.as_deref())?;
        let (meta, shard) = &target;
        known.clone()?;
        let not_found = || json!({"_index": meta.name, "_id": doc.id, "found": false});
        let Some(found) = reader.document(&target, &doc.id, (how, &doc.shown))? else {
            return Ok(not_found());
        };
        let stored = found.stored;
        doc.version.check(meta, &doc.id, stored.version)?;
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
        if !found.ignored.is_empty() {
            out["_ignored"] = found.ignored.into();
        }
        out["found"] = true.into();
        if !found.fields.is_empty() {
            out["fields"] = found.fields.into();
        }
        let filter = doc.shown.filter();
        if let (true, Some(source)) = (filter.enabled, found.source) {
            out["_source"] = Value::Object(filter.apply(source));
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
