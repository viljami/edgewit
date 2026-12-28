//! OpenSearch's snapshot management API, `_plugins/_sm/policies` (ADR 0072): create, update, get, list, delete,
//! start, stop and explain policies. The policies run in the background.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/snapshots/sm-api/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, Uri, header::LOCATION},
    response::Response,
};
use edgewit_core::{
    catalog::glob_matches,
    engine::Engine,
    error::{ErrorKind, IndexError},
    search::now,
    sm::{self, Policy},
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    indices::blocking,
    ism::teams::{Keeper, SnapshotKeeper},
    params, render,
    rollups::answer,
};

/// The policy `name` that `body` describes, refused as OpenSearch refuses it.
fn parse(name: &str, body: &[u8]) -> Result<Policy, IndexError> {
    sm::validate_name(name)?;
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(IndexError::parse("request body is required"));
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?;
    Policy::parse(name, &value, now())
}

/// The answer to a create or update: the policy, with its `Location`.
fn written(entry: &sm::store::Entry, status: StatusCode, pretty: bool) -> Response {
    let mut response = render::json(&entry.render(true), pretty);
    *response.status_mut() = status;
    if let Ok(location) =
        HeaderValue::from_str(&format!("/_plugins/_sm/policies/{}", entry.policy.name))
    {
        response.headers_mut().insert(LOCATION, location);
    }
    response
}

/// Refuses the policy `name` of another team. One that is not there is for the caller to refuse.
fn check_use(engine: &Engine, keeper: &Keeper, name: &str) -> Result<(), IndexError> {
    let what = "snapshot management policy";
    match engine.sm().get(name) {
        Ok(entry) => keeper.check_use(what, name, entry.policy.owners.as_deref()),
        Err(error) if error.kind == ErrorKind::StatusException => Ok(()),
        Err(error) => Err(error),
    }
}

/// Handles `POST /_plugins/_sm/policies/{name}`: creates a policy.
///
/// # Errors
///
/// 400 for a refused policy, 409 when the policy exists.
#[utoipa::path(
    post,
    path = "/_plugins/_sm/policies/{name}",
    params(("name" = String, Path, description = "The policy name.")),
    responses(
        (status = 201, description = "The policy was created.", content_type = "application/json"),
        (status = 400, description = "A refused policy."),
        (status = 409, description = "A policy with this name exists."),
    )
)]
pub async fn create(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["refresh"])?;
    let pretty = render::is_pretty(&query)?;
    let mut policy = parse(&name, &body).map_err(OpenSearchError::from)?;
    policy.owners = keeper.owners();
    let entry = blocking(move || {
        keeper.check()?;
        engine.sm().create(policy, now())
    });
    let entry = entry.await?;
    Ok(written(&entry, StatusCode::CREATED, pretty))
}

/// Handles `PUT /_plugins/_sm/policies/{name}?if_seq_no=&if_primary_term=`: replaces a policy.
///
/// # Errors
///
/// 400 for a refused policy or no `if_seq_no` and `if_primary_term`, 409 for a policy elsewhere or missing.
#[utoipa::path(
    put,
    path = "/_plugins/_sm/policies/{name}",
    params(("name" = String, Path, description = "The policy name.")),
    responses(
        (status = 200, description = "The policy was replaced.", content_type = "application/json"),
        (status = 400, description = "A refused policy."),
        (status = 409, description = "The policy is missing or was changed meanwhile."),
    )
)]
pub async fn update(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["if_seq_no", "if_primary_term", "refresh"])?;
    let pretty = render::is_pretty(&query)?;
    let number = |key: &str| {
        query
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.parse::<u64>().ok())
    };
    let mut policy = parse(&name, &body).map_err(OpenSearchError::from)?;
    policy.owners = keeper.owners();
    let (Some(seq_no), Some(primary_term)) = (number("if_seq_no"), number("if_primary_term"))
    else {
        return Err(OpenSearchError::from(IndexError::validation(
            "Sequence number and primary term must be provided when updating a snapshot management policy",
        ))
        .into());
    };
    let entry = blocking(move || {
        keeper.check()?;
        check_use(&engine, &keeper, &name)?;
        engine.sm().update(policy, seq_no, primary_term, now())
    });
    let entry = entry.await?;
    Ok(written(&entry, StatusCode::OK, pretty))
}

/// Handles `GET /_plugins/_sm/policies/{name}`.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy.
#[utoipa::path(
    get,
    path = "/_plugins/_sm/policies/{name}",
    params(("name" = String, Path, description = "The policy name.")),
    responses((status = 200, description = "The policy.", content_type = "application/json"))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        check_use(&engine, &keeper, &name)?;
        engine.sm().get(&name).map(|entry| entry.render(true))
    })
    .await
}

/// Handles `GET /_plugins/_sm/policies`: the policies whose names match `queryString`, sorted by name, a page of
/// `size` from `from`.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_sm/policies",
    responses((status = 200, description = "The policies.", content_type = "application/json"))
)]
pub async fn list(
    State(engine): State<Arc<Engine>>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let allowed = ["from", "size", "sortField", "sortOrder", "queryString"];
    let param = |key: &str| query.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let from = param("from")
        .and_then(|from| from.parse().ok())
        .unwrap_or(0);
    let size = param("size")
        .and_then(|size| size.parse().ok())
        .unwrap_or(20);
    let descending = param("sortOrder").is_some_and(|order| order.eq_ignore_ascii_case("desc"));
    let pattern = param("queryString").unwrap_or_else(|| "*".to_owned());
    answer(&uri, &query, &allowed, move || {
        let mut entries: Vec<_> = engine
            .sm()
            .list()?
            .into_iter()
            .filter(|entry| glob_matches(&pattern, &entry.policy.name))
            .filter(|entry| keeper.may_use(entry.policy.owners.as_deref()))
            .collect();
        if descending {
            entries.reverse();
        }
        let total = entries.len();
        let policies: Vec<Value> = entries
            .iter()
            .skip(from)
            .take(size)
            .map(|entry| entry.render(false))
            .collect();
        Ok(json!({"policies": policies, "total_policies": total}))
    })
    .await
}

/// Handles `DELETE /_plugins/_sm/policies/{name}`. The policy's snapshots stay.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy.
#[utoipa::path(
    delete,
    path = "/_plugins/_sm/policies/{name}",
    params(("name" = String, Path, description = "The policy name.")),
    responses((status = 200, description = "The policy was deleted.", content_type = "application/json"))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &["refresh"], move || {
        check_use(&engine, &keeper, &name)?;
        let entry = engine.sm().delete(&name)?;
        Ok(json!({
            "_index": ".opendistro-ism-config",
            "_id": entry.id(),
            "_version": entry.version,
            "result": "deleted",
            "forced_refresh": true,
            "_shards": {"total": 2, "successful": 1, "failed": 0},
            "_seq_no": entry.seq_no,
            "_primary_term": 1,
        }))
    })
    .await
}

/// Handles `POST /_plugins/_sm/policies/{name}/_start`.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy.
#[utoipa::path(
    post,
    path = "/_plugins/_sm/policies/{name}/_start",
    params(("name" = String, Path, description = "The policy name.")),
    responses((status = 200, description = "The policy runs.", content_type = "application/json"))
)]
pub async fn start(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        check_use(&engine, &keeper, &name)?;
        engine.sm().set_enabled(&name, true, now())?;
        Ok(json!({"acknowledged": true}))
    })
    .await
}

/// Handles `POST /_plugins/_sm/policies/{name}/_stop`.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy.
#[utoipa::path(
    post,
    path = "/_plugins/_sm/policies/{name}/_stop",
    params(("name" = String, Path, description = "The policy name.")),
    responses((status = 200, description = "The policy no longer runs.", content_type = "application/json"))
)]
pub async fn stop(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        check_use(&engine, &keeper, &name)?;
        engine.sm().set_enabled(&name, false, now())?;
        Ok(json!({"acknowledged": true}))
    })
    .await
}

/// Handles `GET /_plugins/_sm/policies/{names}/_explain`: where the policies whose names match the comma-separated
/// names or patterns are.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_sm/policies/{names}/_explain",
    params(("names" = String, Path, description = "Policy names or patterns, comma-separated.")),
    responses((status = 200, description = "The policies' states.", content_type = "application/json"))
)]
pub async fn explain(
    State(engine): State<Arc<Engine>>,
    Path(names): Path<String>,
    SnapshotKeeper(keeper): SnapshotKeeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        let policies: Vec<Value> = engine
            .sm()
            .list()?
            .iter()
            .filter(|entry| {
                names
                    .split(',')
                    .any(|name| glob_matches(name.trim(), &entry.policy.name))
            })
            .filter(|entry| keeper.may_use(entry.policy.owners.as_deref()))
            .map(sm::store::Entry::explain)
            .collect();
        Ok(json!({"policies": policies}))
    })
    .await
}
