//! Single-document APIs (spec §5, ADR 0006): index (`_doc`), create (`_create`), get, check and delete.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-document/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderValue, Method, StatusCode, Uri, header},
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    document,
    engine::Engine,
    error::IndexError,
    id,
    shard::{Change, Outcome, Shard, Written},
};
use serde_json::{Value, json};

use crate::{
    active_shards::ActiveShards,
    error::OpenSearchError,
    indices::{blocking, bodiless, reject_path},
    params, render,
};

/// The parameters of every write besides the global ones.
pub(crate) const WRITE_PARAMS: &[&str] = &["refresh", "timeout", "wait_for_active_shards"];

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

/// How an index request treats an existing document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// `_doc`: create or replace.
    Index,
    /// `_create`: 409 when it exists.
    Create,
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
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        engine,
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
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        engine,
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
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        engine,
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
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        engine,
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
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    index_document(
        engine,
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
    params::check(&uri, &query, WRITE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = Refresh::parse(&query)?;
    let active = ActiveShards::parse(&query)?;
    let (meta, written) = blocking(move || {
        id::check(&id)?;
        let (meta, shard) = engine.index_for(&index, &id)?;
        active.wait(&meta, &shard)?;
        let written = shard.write(&id, |_| Ok(Change::Delete))?;
        refresh.apply(&shard)?;
        Ok((meta, (id, written)))
    })
    .await?;
    Ok(written_response(
        &meta, &written.0, written.1, refresh, pretty, None,
    ))
}

/// Handles `GET /{index}/_doc/{id}`: real-time (spec §3 D6), so it sees every acknowledged write.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index, 503 during recovery.
#[utoipa::path(
    get,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "The document."), (status = 404, description = "No such document."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let (name, id, found) = lookup(engine, index, id).await?;
    let Some((version, seq_no, source)) = found else {
        let body = json!({"_index": name, "_id": id, "found": false});
        return Ok(with_status(
            render::json(&body, pretty),
            StatusCode::NOT_FOUND,
        ));
    };
    let body = json!({
        "_index": name,
        "_id": id,
        "_version": version,
        "_seq_no": seq_no,
        "_primary_term": 1,
        "found": true,
        "_source": source,
    });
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
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    if reject_path(&Method::HEAD, uri.path(), &index).is_err()
        || params::check(&uri, &query, &[]).is_err()
        || render::is_pretty(&query).is_err()
    {
        return Err(bodiless(StatusCode::BAD_REQUEST, "application/json"));
    }
    match lookup(engine, index, id).await {
        Ok((_, _, Some(_))) => Ok(bodiless(StatusCode::OK, "application/json; charset=UTF-8")),
        Ok((_, _, None)) => Err(bodiless(
            StatusCode::NOT_FOUND,
            "application/json; charset=UTF-8",
        )),
        Err(error) => Err(bodiless(error.status(), "application/json")),
    }
}

/// The index name, the id, and the document's version, `seq_no` and source when it exists.
type Found = (String, String, Option<(u64, u64, Value)>);

async fn lookup(engine: Arc<Engine>, index: String, id: String) -> Result<Found, OpenSearchError> {
    blocking(move || {
        let (meta, shard) = engine.read_index_for(&index, &id)?;
        let found = match shard.get(&id)? {
            Some(doc) => {
                let source = serde_json::from_str(&doc.source).map_err(std::io::Error::other)?;
                Some((doc.version, doc.seq_no, source))
            }
            None => None,
        };
        Ok((meta.name, id, found))
    })
    .await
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

/// Indexes the body as document `id` (generated when `None`).
async fn index_document(
    engine: Arc<Engine>,
    request: IndexRequest,
    mode: Mode,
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
    params::check(&uri, &query, WRITE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = Refresh::parse(&query)?;
    let active = ActiveShards::parse(&query)?;
    let (meta, (id, written)) = blocking(move || {
        let id = match id {
            Some(id) => {
                id::check(&id)?;
                id
            }
            None => id::generate()?,
        };
        let (mut meta, mut shard) = engine.index_for(&index, &id)?;
        let fields = document::parse(&body)?;
        if engine.map_dynamic(&meta, &fields)?.is_some() {
            (meta, shard) = engine.index_for(&index, &id)?;
        }
        document::check(&meta.mappings, &id, &fields)?;
        active.wait(&meta, &shard)?;
        let source = String::from_utf8_lossy(&body).into_owned();
        let written = shard.write(&id, |current| match (mode, current) {
            (Mode::Create, Some(current)) => Err(IndexError::document_exists(
                &id,
                current.version,
                &meta.name,
                &meta.uuid,
            )),
            _ => Ok(Change::Index(source)),
        })?;
        refresh.apply(&shard)?;
        Ok((meta, (id, written)))
    })
    .await?;
    Ok(written_response(&meta, &id, written, refresh, pretty, None))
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
        "_primary_term": 1,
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

#[cfg(test)]
mod tests;
