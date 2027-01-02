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
    engine::Engine,
    error::IndexError,
    id,
    shard::{Change, Outcome, Shard, Written},
};
use serde_json::{Value, json};

use self::{index::IndexRequest, op_type::Mode};
use crate::{
    active_shards::ActiveShards,
    error::OpenSearchError,
    indices::{blocking, reject_path},
    ingest::Ingest,
    params, render,
    workload::busy,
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
    if_match::REQUIRE_ALIAS,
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
    ingest: Ingest,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index::run(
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
    ingest: Ingest,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index::run(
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
    ingest: Ingest,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index::run(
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
    ingest: Ingest,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index::run(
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
    ingest: Ingest,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index::run(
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
        condition.validate(false, true)?;
        let (meta, shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        meta.settings.followed(&meta.name)?;
        check_write(&meta, &index, Op::Change)?;
        meta.settings.allow_client(&meta.name, Level::Delete)?;
        engine.catalog().check_mutable([&meta.name])?;
        busy::refuse_write()?;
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
        &meta,
        (&written.0, None),
        written.1,
        refresh,
        pretty,
        None,
    ))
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

/// OpenSearch's answer to an update that found no document, and whose script made none.
pub(crate) fn nothing(index: &str, id: &str) -> Value {
    json!({
        "_index": index,
        "_id": id,
        "_version": -1,
        "result": "noop",
        "_shards": {"total": 0, "successful": 0, "failed": 0},
        "get": {"found": false},
    })
}

/// OpenSearch's answer to a write: 201 with `Location` when created, 404 for a delete that found nothing, else 200;
/// with `get`, the written document as `_update` returns it when asked for its `_source`. The document is named by its id
/// and its custom `routing`, which a `Location` has too.
pub(crate) fn written_response(
    meta: &IndexMeta,
    (id, routing): (&str, Option<&str>),
    written: Written,
    refresh: Refresh,
    pretty: bool,
    get: Option<Value>,
) -> Response {
    let noop = written.outcome == Outcome::Noop;
    let copies = meta.settings.copies();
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
            let mut location = format!("/{}/_doc/{}", encode(&meta.name), encode(id));
            if let Some(routing) = routing {
                location = format!("{location}?routing={}", encode(routing));
            }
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
pub(crate) mod index;
pub(crate) mod op_type;
pub mod read;
pub(crate) mod routes;
#[cfg(test)]
mod tests;
pub(crate) mod wanted;
