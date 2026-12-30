//! Stored scripts (ADR 0220): `PUT|POST /_scripts/{id}[/{context}]`, `GET|DELETE /_scripts/{id}`.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::{engine::Engine, scripts::StoredScript};
use serde_json::json;

use crate::{indices::blocking, params, render};

pub mod languages;
pub mod painless;

/// `cluster_manager_timeout` is that of [`crate::manager_timeout`].
const PUT_PARAMS: &[&str] = &["context", "cluster_manager_timeout", "timeout"];
const GET_PARAMS: &[&str] = &["cluster_manager_timeout"];
const DELETE_PARAMS: &[&str] = &["cluster_manager_timeout", "timeout"];

type Params = Query<Vec<(String, String)>>;

/// Handles `PUT /_scripts/{id}`: stores a script, or replaces it. With `context` the script must do for what it names.
///
/// # Errors
///
/// 400 for a refused body, a language that Edgewit does not run, or a script that does not do for its context.
#[utoipa::path(
    put,
    path = "/_scripts/{id}",
    params(("id" = String, Path, description = "The script's id.")),
    responses((status = 200, description = "The script was stored.", content_type = "application/json"))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let context = params::last(&query, "context").map(str::to_owned);
    store(engine, id, context, &uri, &query, body).await
}

/// Handles `POST /_scripts/{id}`, the same as `PUT`.
///
/// # Errors
///
/// As `PUT /_scripts/{id}`.
#[utoipa::path(
    post,
    path = "/_scripts/{id}",
    params(("id" = String, Path, description = "The script's id.")),
    responses((status = 200, description = "The script was stored.", content_type = "application/json"))
)]
pub async fn post(
    state: State<Arc<Engine>>,
    path: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    put(state, path, uri, query, body).await
}

/// Handles `PUT /_scripts/{id}/{context}`: stores a script that must do for `context`, such as `update`, or `template` for a search template.
///
/// # Errors
///
/// As `PUT /_scripts/{id}`.
#[utoipa::path(
    put,
    path = "/_scripts/{id}/{context}",
    params(
        ("id" = String, Path, description = "The script's id."),
        ("context" = String, Path, description = "What the script is for, such as `update` or `template`.")
    ),
    responses((status = 200, description = "The script was stored.", content_type = "application/json"))
)]
pub async fn put_for(
    State(engine): State<Arc<Engine>>,
    Path((id, context)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    store(engine, id, Some(context), &uri, &query, body).await
}

/// Handles `POST /_scripts/{id}/{context}`, the same as `PUT`.
///
/// # Errors
///
/// As `PUT /_scripts/{id}`.
#[utoipa::path(
    post,
    path = "/_scripts/{id}/{context}",
    params(
        ("id" = String, Path, description = "The script's id."),
        ("context" = String, Path, description = "What the script is for: `template`.")
    ),
    responses((status = 200, description = "The script was stored.", content_type = "application/json"))
)]
pub async fn post_for(
    state: State<Arc<Engine>>,
    path: Path<(String, String)>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    put_for(state, path, uri, query, body).await
}

async fn store(
    engine: Arc<Engine>,
    id: String,
    context: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
) -> Result<Response, Response> {
    params::check(uri, query, PUT_PARAMS)?;
    params::time_value(query, "timeout")?;
    let pretty = render::is_pretty(query)?;
    blocking(move || {
        let script = StoredScript::parse(&id, &body)?;
        if let Some(context) = context {
            script.check(&id, &context)?;
        }
        engine.scripts().put(&id, script)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_scripts/{id}`.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_scripts/{id}",
    params(("id" = String, Path, description = "The script's id.")),
    responses(
        (status = 200, description = "`script`: its `lang`, `source` and `options`.", content_type = "application/json"),
        (status = 404, description = "`found` is `false`.", content_type = "application/json")
    )
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, GET_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let named = id.clone();
    let script = blocking(move || engine.scripts().get(&named)).await?;
    let mut shown = json!({"_id": id, "found": script.is_some()});
    let is_missing = script.is_none();
    if let Some(script) = script {
        shown["script"] = json!(script);
    }
    let mut answer = render::json(&shown, pretty);
    if is_missing {
        *answer.status_mut() = StatusCode::NOT_FOUND;
    }
    Ok(answer)
}

/// Handles `DELETE /_scripts/{id}`.
///
/// # Errors
///
/// 404 `resource_not_found_exception` when there is none.
#[utoipa::path(
    delete,
    path = "/_scripts/{id}",
    params(("id" = String, Path, description = "The script's id.")),
    responses((status = 200, description = "The script was deleted.", content_type = "application/json"))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, DELETE_PARAMS)?;
    params::time_value(&query, "timeout")?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || engine.scripts().delete(&id)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
