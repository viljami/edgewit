//! Legacy index templates (ADR 0200): `PUT|POST|GET|HEAD|DELETE /_template/{name}` and `GET /_template`.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    template::legacy,
};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    indices::{blocking, bodiless},
    params, render,
};

/// `cause` changes nothing, as in OpenSearch, where it is in a log line.
const PUT_PARAMS: &[&str] = &["create", "cause", "order", "cluster_manager_timeout"];
const GET_PARAMS: &[&str] = &["flat_settings", "local", "cluster_manager_timeout"];
const DELETE_PARAMS: &[&str] = &["cluster_manager_timeout"];

type Params = Query<Vec<(String, String)>>;

/// Handles `PUT /_template/{name}`: creates or replaces the template; with `?create=true` only creates.
///
/// # Errors
///
/// 400 for a refused body, or an existing name with `create`.
#[utoipa::path(
    put,
    path = "/_template/{name}",
    params(("name" = String, Path, description = "The template's name.")),
    responses((status = 200, description = "The template was stored.", content_type = "application/json"))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PUT_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let create = params::boolean(&query, "create")?.unwrap_or(false);
    let order = order(&query)?;
    let parsed = legacy::parse(&name, &body, order).map_err(OpenSearchError::from)?;
    blocking(move || engine.legacy_templates().put(&name, parsed, create)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// The `order` of a template whose body has none.
fn order(query: &[(String, String)]) -> Result<i32, OpenSearchError> {
    params::last(query, "order").map_or(Ok(0), |value| {
        value.parse().map_err(|_| {
            let cause = IndexError::of(
                ErrorKind::NumberFormatException,
                format!("For input string: \"{value}\""),
            );
            IndexError::illegal_argument(format!(
                "Failed to parse int parameter [order] with value [{value}]"
            ))
            .with_caused_by(cause)
            .into()
        })
    })
}

/// Handles `POST /_template/{name}`, the same as `PUT`.
///
/// # Errors
///
/// As `PUT`.
#[utoipa::path(
    post,
    path = "/_template/{name}",
    params(("name" = String, Path, description = "The template's name.")),
    responses((status = 200, description = "The template was stored.", content_type = "application/json"))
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

/// Handles `GET /_template/{name}`: `name` is a comma list of names and `*` globs. Without a match it is a 404 with an empty
/// object.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_template/{name}",
    params(("name" = String, Path, description = "Template names or `*` globs.")),
    responses(
        (status = 200, description = "The matching templates, by name.", content_type = "application/json"),
        (status = 404, description = "An empty object: no template matches.", content_type = "application/json")
    )
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(engine, &uri, &query, Some(name)).await
}

/// Handles `GET /_template`: every legacy template.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_template",
    responses((status = 200, description = "Every legacy template, by name.", content_type = "application/json"))
)]
pub async fn get_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(engine, &uri, &query, None).await
}

async fn list(
    engine: Arc<Engine>,
    uri: &Uri,
    query: &[(String, String)],
    names: Option<String>,
) -> Result<Response, Response> {
    params::check(uri, query, GET_PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let flat = params::boolean(query, "flat_settings")?.unwrap_or(false);
    let is_named = names.is_some();
    let found = blocking(move || engine.legacy_templates().get(names.as_deref())).await?;
    let shown: Map<String, Value> = found
        .into_iter()
        .map(|(name, template)| (name, template.render(flat)))
        .collect();
    let is_missing = is_named && shown.is_empty();
    let mut answer = render::json(&Value::Object(shown), pretty);
    if is_missing {
        *answer.status_mut() = StatusCode::NOT_FOUND;
    }
    Ok(answer)
}

/// Handles `HEAD /_template/{name}`: 200 when it exists, else 404, without a body.
#[utoipa::path(
    head,
    path = "/_template/{name}",
    params(("name" = String, Path, description = "The template's name.")),
    responses((status = 200, description = "It exists."), (status = 404, description = "It does not."))
)]
pub async fn head(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Response {
    if params::check(&uri, &query, GET_PARAMS).is_err() {
        return bodiless(StatusCode::BAD_REQUEST, "application/json");
    }
    match blocking(move || engine.legacy_templates().get(Some(&name))).await {
        Ok(found) if !found.is_empty() => {
            bodiless(StatusCode::OK, "application/json; charset=UTF-8")
        }
        Ok(_) => bodiless(StatusCode::NOT_FOUND, "application/json"),
        Err(error) => bodiless(error.status(), "application/json"),
    }
}

/// Handles `DELETE /_template/{name}`: `name` may have `*` globs.
///
/// # Errors
///
/// 404 `index_template_missing_exception`.
#[utoipa::path(
    delete,
    path = "/_template/{name}",
    params(("name" = String, Path, description = "The template's name.")),
    responses((status = 200, description = "The template was deleted.", content_type = "application/json"))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, DELETE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || engine.legacy_templates().delete(&name)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
