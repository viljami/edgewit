//! `GET` and `HEAD /{index}/_doc/{id}`: real-time reads of one document (spec §3 D6), and its source alone
//! ([`source`]). Under document-level security, a document the user may not read is not found, and one that has to match
//! the role's query is found once it is refreshed, as a search finds it; under field-level security its `_source` lacks
//! the hidden fields (ADR 0040).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>

use std::sync::Arc;

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{engine::Engine, if_version::IfVersion};
use serde_json::{Map, Value, json};

use super::{
    wanted::{self, Found, Shown},
    with_status,
};
use crate::{
    error::OpenSearchError,
    indices::{blocking, bodiless, reject_path},
    params, render,
    security::{Caller, restrictions::Reader},
};

pub mod source;

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /{index}/_doc/{id}`: real-time (spec §3 D6), so it sees every acknowledged write.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index, 409 for another `version`, 503 during recovery.
#[utoipa::path(
    get,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "The document."), (status = 404, description = "No such document."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(&uri, &query, READ_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let read = Read::parse(&query)?;
    let filter = read.shown.filter();
    let reader = Reader::new(caller.as_deref());
    let (name, id, found) = lookup(engine, reader, (index, id), read).await?;
    let Some(Doc {
        version,
        seq_no,
        primary_term,
        routing,
        ignored,
        source,
        fields,
    }) = found
    else {
        let body = json!({"_index": name, "_id": id, "found": false});
        return Ok(with_status(
            render::json(&body, pretty),
            StatusCode::NOT_FOUND,
        ));
    };
    let mut body = json!({
        "_index": name,
        "_id": id,
        "_version": version,
        "_seq_no": seq_no,
        "_primary_term": primary_term,
    });
    if let Some(routing) = routing {
        body["_routing"] = routing.into();
    }
    if !ignored.is_empty() {
        body["_ignored"] = ignored.into();
    }
    body["found"] = true.into();
    if !fields.is_empty() {
        body["fields"] = fields.into();
    }
    if let (true, Some(source)) = (filter.enabled, source) {
        body["_source"] = Value::Object(filter.apply(source));
    }
    Ok(render::json(&body, pretty))
}

/// Handles `HEAD /{index}/_doc/{id}`: 200 when the document exists, 404 when not; never a body.
///
/// # Errors
///
/// The statuses of `GET`, without a body.
#[utoipa::path(
    head,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "The document exists."), (status = 404, description = "No such document or index."))
)]
pub async fn head(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    path: Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let read = params::check(&uri, &query, READ_PARAMS).and_then(|()| Read::parse(&query));
    exists(engine, caller, path, (&uri, &query), read, |_| true).await
}

/// The answer to a `HEAD` of a document: its status alone, by whether it is there and `is_it`.
async fn exists(
    engine: Arc<Engine>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    (uri, query): (&Uri, &[(String, String)]),
    read: Result<Read, OpenSearchError>,
    is_it: fn(&Doc) -> bool,
) -> Result<Response, Response> {
    let read = match read {
        Ok(read)
            if reject_path(&Method::HEAD, uri.path(), &index).is_ok()
                && render::is_pretty(query).is_ok() =>
        {
            read
        }
        _ => return Err(bodiless(StatusCode::BAD_REQUEST, "application/json")),
    };
    let reader = Reader::new(caller.as_deref());
    match lookup(engine, reader, (index, id), read).await {
        Ok((_, _, Some(doc))) if is_it(&doc) => {
            Ok(bodiless(StatusCode::OK, "application/json; charset=UTF-8"))
        }
        Ok(_) => Err(bodiless(
            StatusCode::NOT_FOUND,
            "application/json; charset=UTF-8",
        )),
        Err(error) => Err(bodiless(error.status(), "application/json")),
    }
}

/// The parameters of a single-document read besides the global ones.
const READ_PARAMS: &[&str] = &[
    "_source",
    "_source_excludes",
    "_source_includes",
    "preference",
    "realtime",
    "refresh",
    "routing",
    "stored_fields",
    "version",
    "version_type",
];

/// The request's custom `routing`; an empty one is none, as in OpenSearch.
pub(crate) fn routing(query: &[(String, String)]) -> Option<String> {
    params::last(query, "routing")
        .filter(|routing| !routing.is_empty())
        .map(str::to_owned)
}

/// A document found, as a read shows it.
struct Doc {
    version: u64,
    seq_no: u64,
    primary_term: u64,
    /// The custom `routing` it was indexed with.
    routing: Option<String>,
    /// The fields with values that did not fit them.
    ignored: Vec<String>,
    /// `None` when the mappings turn `_source` off.
    source: Option<Map<String, Value>>,
    /// The fields that `stored_fields` names.
    fields: Map<String, Value>,
}

/// What a read asks for besides its document.
struct Read {
    shown: Shown,
    version: IfVersion,
    how: Found,
    routing: Option<String>,
}

impl Read {
    fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        wanted::check_preference(query)?;
        let version = wanted::version(query)?;
        version.validate()?;
        Ok(Self {
            shown: Shown::parse(query)?,
            version,
            how: Found::parse(query)?,
            routing: routing(query),
        })
    }
}

/// The index name, the id, and the document when it exists.
type Answer = (String, String, Option<Doc>);

async fn lookup(
    engine: Arc<Engine>,
    reader: Reader,
    (index, id): (String, String),
    read: Read,
) -> Result<Answer, OpenSearchError> {
    blocking(move || {
        let (meta, shard) = engine.read_index_routed(&index, &id, read.routing.as_deref())?;
        let target = (meta, shard);
        let found = reader.document(&target, &id, (read.how, &read.shown))?;
        let (meta, shard) = target;
        let Some(found) = found else {
            return Ok((meta.name, id, None));
        };
        let doc = found.stored;
        // Only now, so that a conflict tells nobody of a document they may not read.
        read.version.check(&meta, &id, doc.version)?;
        let doc = Doc {
            version: doc.version,
            seq_no: doc.seq_no,
            primary_term: shard.primary_term(),
            routing: doc.routing,
            ignored: found.ignored,
            source: found.source,
            fields: found.fields,
        };
        Ok((meta.name, id, Some(doc)))
    })
    .await
}
