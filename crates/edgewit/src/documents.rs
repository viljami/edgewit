//! Single-document APIs (spec §5, ADR 0006): index (`_doc`), create (`_create`), get, check and delete.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-document/>

use edgewit_core::settings::Level;
use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderValue, Method, StatusCode, Uri, header},
    response::Response,
};
use edgewit_core::{
    alias::routing::of_document,
    catalog::IndexMeta,
    data_stream::{Op, check_write},
    document::{self, Rules},
    engine::Engine,
    error::IndexError,
    id,
    shard::{Change, Outcome, Shard, Written},
    store::StoredDoc,
};
use serde_json::{Value, json};

use self::op_type::Mode;
use crate::{
    active_shards::ActiveShards,
    error::OpenSearchError,
    indices::{blocking, reject_path},
    ingest::{
        Ingest,
        apply::{Prepared, Write},
    },
    params, render,
};

/// The parameters of every write besides the global ones.
pub(crate) const WRITE_PARAMS: &[&str] =
    &["refresh", "timeout", "wait_for_active_shards", "routing"];

/// The parameters of a write that indexes documents: those of every write, and the ingest `pipeline` (ADR 0042).
pub(crate) const INDEX_PARAMS: &[&str] = &[
    "refresh",
    "timeout",
    "wait_for_active_shards",
    "routing",
    "pipeline",
];

/// What a write asks for after it is acknowledged (spec §3 D6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refresh {
    No,
    /// `?refresh` or `?refresh=true`: refresh now and say so (`forced_refresh`).
    Yes,
    /// `?refresh=wait_for`: return once the write is visible. Edgewit refreshes now (ADR 0006).
    WaitFor,
}

impl Refresh {
    /// The last `refresh` parameter, with OpenSearch's error for any other value. Also checks `timeout`, which
    /// every write accepts and a single node never waits for.
    pub(crate) fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        params::time_value(query, "timeout")?;
        match params::last(query, "refresh") {
            None | Some("false") => Ok(Self::No),
            Some("" | "true") => Ok(Self::Yes),
            Some("wait_for") => Ok(Self::WaitFor),
            Some(other) => Err(OpenSearchError::illegal_argument(format!(
                "Unknown value for refresh: [{other}]."
            ))),
        }
    }

    /// Refreshes `shard`, and its replicas in a cluster, when asked to.
    pub(crate) fn apply(self, shard: &Shard) -> Result<(), IndexError> {
        if self != Self::No {
            shard.refresh_copies()?;
        }
        Ok(())
    }
}

/// Handles `PUT /{index}/_doc/{id}`.
///
/// # Errors
///
/// OpenSearch's errors: 400 for a bad parameter, id or document, 404 for a missing index, 503 during recovery.
#[utoipa::path(
    put,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 201, description = "Created."), (status = 200, description = "Replaced."))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        (engine, ingest),
        IndexRequest {
            method: Method::PUT,
            index,
            id: Some(id),
            uri,
            query,
            body,
        },
        Mode::Index,
    )
    .await
}

/// Handles `POST /{index}/_doc/{id}`, the same as `PUT`.
///
/// # Errors
///
/// Those of `PUT /{index}/_doc/{id}`.
#[utoipa::path(
    post,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 201, description = "Created."), (status = 200, description = "Replaced."))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        (engine, ingest),
        IndexRequest {
            method: Method::POST,
            index,
            id: Some(id),
            uri,
            query,
            body,
        },
        Mode::Index,
    )
    .await
}

/// Handles `POST /{index}/_doc`: indexes under a generated id.
///
/// # Errors
///
/// Those of `PUT /{index}/_doc/{id}`.
#[utoipa::path(
    post,
    path = "/{index}/_doc",
    params(("index" = String, Path, description = "The index.")),
    responses((status = 201, description = "Created under a generated `_id`."))
)]
pub async fn post_auto_id(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        (engine, ingest),
        IndexRequest {
            method: Method::POST,
            index,
            id: None,
            uri,
            query,
            body,
        },
        Mode::Index,
    )
    .await
}

/// Handles `PUT /{index}/_create/{id}`: creates only.
///
/// # Errors
///
/// Those of `PUT /{index}/_doc/{id}`, and 409 `version_conflict_engine_exception` when the document exists.
#[utoipa::path(
    put,
    path = "/{index}/_create/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 201, description = "Created."), (status = 409, description = "The document exists."))
)]
pub async fn create_put(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        (engine, ingest),
        IndexRequest {
            method: Method::PUT,
            index,
            id: Some(id),
            uri,
            query,
            body,
        },
        Mode::Create,
    )
    .await
}

/// Handles `POST /{index}/_create/{id}`, the same as `PUT`.
///
/// # Errors
///
/// Those of `PUT /{index}/_create/{id}`.
#[utoipa::path(
    post,
    path = "/{index}/_create/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 201, description = "Created."), (status = 409, description = "The document exists."))
)]
pub async fn create_post(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        (engine, ingest),
        IndexRequest {
            method: Method::POST,
            index,
            id: Some(id),
            uri,
            query,
            body,
        },
        Mode::Create,
    )
    .await
}

/// Handles `DELETE /{index}/_doc/{id}`. A missing document is a 404 with `result: not_found`, which still takes a
/// `_seq_no`, as in OpenSearch.
///
/// # Errors
///
/// 400 for a bad parameter or id, 404 for a missing index, 503 during recovery.
#[utoipa::path(
    delete,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "Deleted."), (status = 404, description = "No such document."))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::DELETE, uri.path(), &index)?;
    params::check(&uri, &query, &[WRITE_PARAMS, if_match::PARAMS].concat())?;
    let condition = if_match::parse(&query)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = Refresh::parse(&query)?;
    let active = ActiveShards::parse(&query)?;
    let routing = read::routing(&query);
    let (meta, written) = blocking(move || {
        id::check(&id)?;
        condition.validate(false)?;
        let (meta, shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        meta.settings.followed(&meta.name)?;
        check_write(&meta, &index, Op::Change)?;
        meta.settings.allow(&meta.name, Level::Delete)?;
        active.wait(&meta, &shard)?;
        let delete = condition.guard(
            &meta,
            &id,
            shard.primary_term(),
            Box::new(|_| Ok(Change::Delete)),
        );
        let routing = of_document(&meta, &index, routing.as_deref())?;
        let written = shard.write_routed(&id, routing, delete)?;
        refresh.apply(&shard)?;
        Ok((meta, (id, written)))
    })
    .await?;
    Ok(written_response(
        &meta, &written.0, written.1, refresh, pretty, None,
    ))
}

/// An index request as the handlers receive it.
struct IndexRequest {
    method: Method,
    index: String,
    /// `None` asks for a generated id.
    id: Option<String>,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
}

/// Indexes the body as document `id` (generated when `None`), after its ingest pipelines.
async fn index_document(
    (engine, ingest): (Arc<Engine>, Ingest),
    request: IndexRequest,
    endpoint: Mode,
) -> Result<Response, Response> {
    let IndexRequest {
        method,
        index,
        id,
        uri,
        query,
        body,
    } = request;
    reject_path(&method, uri.path(), &index)?;
    let accepted = [INDEX_PARAMS, if_match::PARAMS, &[op_type::PARAM]].concat();
    params::check(&uri, &query, &accepted)?;
    let mode = Mode::parse(endpoint, id.is_some(), &query)?;
    let condition = if_match::parse(&query)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = Refresh::parse(&query)?;
    let active = ActiveShards::parse(&query)?;
    let pipeline = params::last(&query, "pipeline").map(str::to_owned);
    let routing = read::routing(&query);
    let indexed = blocking(move || {
        if let Some(id) = &id {
            id::check(id)?;
        }
        condition.validate(mode == Mode::Create || id.is_none())?;
        let write = Write {
            index: &index,
            id: id.as_deref(),
            routing: routing.as_deref(),
            source: &String::from_utf8_lossy(&body),
            pipeline: pipeline.as_deref(),
        };
        let (index, id, routing, source) = match ingest.prepare(&engine, write)?.0 {
            Prepared::Write {
                index,
                id,
                routing,
                source,
            } => (index, id, routing, source),
            Prepared::Dropped { index, id } => {
                return Ok(Indexed::Dropped(index, id.unwrap_or_default()));
            }
        };
        let id = match id {
            Some(id) => {
                id::check(&id)?;
                id
            }
            None => id::document()?,
        };
        ingest.auto_create.ensure(&engine, &index)?;
        let (mut meta, mut shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        check_write(&meta, &index, mode.op(&condition))?;
        meta.settings.allow(&meta.name, Level::Write)?;
        meta.settings.followed(&meta.name)?;
        let fields = document::parse(source.as_bytes())?;
        if engine.map_dynamic(&meta, &id, &fields)?.is_some() {
            (meta, shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        }
        document::check(&Rules::of(&meta), &id, &fields)?;
        let routing = of_document(&meta, &index, routing.as_deref())?;
        active.wait(&meta, &shard)?;
        let index = |current: Option<&StoredDoc>| match (mode, current) {
            (Mode::Create, Some(current)) => Err(IndexError::document_exists(
                &id,
                current.version,
                &meta.name,
                &meta.uuid,
            )),
            _ => Ok(Change::Index(source)),
        };
        let index = condition.guard(&meta, &id, shard.primary_term(), Box::new(index));
        let written = shard.write_routed(&id, routing, index)?;
        refresh.apply(&shard)?;
        Ok(Indexed::Written(Box::new(meta), id, written))
    })
    .await?;
    Ok(match indexed {
        Indexed::Written(meta, id, written) => {
            written_response(&meta, &id, written, refresh, pretty, None)
        }
        Indexed::Dropped(index, id) => render::json(&dropped(&index, &id), pretty),
    })
}

/// What became of an indexed document.
enum Indexed {
    Written(Box<IndexMeta>, String, Written),
    /// An ingest pipeline dropped it: the index and id it had.
    Dropped(String, String),
}

/// OpenSearch's answer for a document an ingest pipeline dropped: a `noop` of version -3 that wrote no copy.
pub(crate) fn dropped(index: &str, id: &str) -> Value {
    json!({
        "_index": index,
        "_id": id,
        "_version": -3,
        "result": "noop",
        "_shards": {"total": 0, "successful": 0, "failed": 0},
    })
}

/// OpenSearch's answer to a write: 201 with `Location` when created, 404 for a delete that found nothing, else 200;
/// with `get`, the written document as `_update` returns it when asked for its `_source`.
pub(crate) fn written_response(
    meta: &IndexMeta,
    id: &str,
    written: Written,
    refresh: Refresh,
    pretty: bool,
    get: Option<Value>,
) -> Response {
    let noop = written.outcome == Outcome::Noop;
    let copies = 1 + u64::from(meta.settings.number_of_replicas);
    let (total, successful) = if noop {
        (0, 0)
    } else {
        (copies, written.copies)
    };
    let mut body = json!({
        "_index": meta.name,
        "_id": id,
        "_version": written.version,
        "result": written.outcome.as_str(),
        "_shards": {"total": total, "successful": successful, "failed": 0},
        "_seq_no": written.seq_no,
        "_primary_term": written.primary_term,
    });
    if refresh == Refresh::Yes && !noop {
        body["forced_refresh"] = Value::Bool(true);
    }
    if let Some(get) = get {
        body["get"] = get;
    }
    let response = render::json(&body, pretty);
    match written.outcome {
        Outcome::Created => {
            let mut response = with_status(response, StatusCode::CREATED);
            let location = format!("/{}/_doc/{}", encode(&meta.name), encode(id));
            if let Ok(location) = HeaderValue::from_str(&location) {
                response.headers_mut().insert(header::LOCATION, location);
            }
            response
        }
        Outcome::NotFound => with_status(response, StatusCode::NOT_FOUND),
        Outcome::Updated | Outcome::Deleted | Outcome::Noop => response,
    }
}

fn with_status(mut response: Response, status: StatusCode) -> Response {
    *response.status_mut() = status;
    response
}

/// Encodes a `Location` segment as OpenSearch does (Java's `URLEncoder`): letters, digits and `.-*_` stay, a space
/// becomes `+`, every other byte `%XX`.
fn encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|byte| match byte {
            b' ' => "+".to_owned(),
            _ if byte.is_ascii_alphanumeric() || b".-*_".contains(&byte) => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

pub(crate) mod if_match;
pub(crate) mod op_type;
pub mod read;
#[cfg(test)]
mod tests;
