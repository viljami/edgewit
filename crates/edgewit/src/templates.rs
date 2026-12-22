//! Composable index templates (T-149): `PUT|POST|GET|HEAD|DELETE /_index_template/{name}` and `GET /_index_template`.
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
    template,
};
use serde_json::{Value, json};

use crate::{
    cluster::Cluster,
    data_streams::check_nodes,
    error::OpenSearchError,
    indices::{blocking, bodiless},
    params, render,
};

/// Accepted besides `create`; `cause`, `timeout` and `cluster_manager_timeout` change nothing on one node.
const PUT_PARAMS: &[&str] = &["create", "cause", "timeout", "cluster_manager_timeout"];
const GET_PARAMS: &[&str] = &["flat_settings", "local", "cluster_manager_timeout"];
const DELETE_PARAMS: &[&str] = &["timeout", "cluster_manager_timeout"];

type Params = Query<Vec<(String, String)>>;

/// Handles `PUT /_index_template/{name}`: creates or replaces the template; with `?create=true` only creates.
///
/// # Errors
///
/// 400 for a refused body, an existing name with `create`, or another template with the same priority and
/// overlapping patterns.
#[utoipa::path(
    put,
    path = "/_index_template/{name}",
    params(("name" = String, Path, description = "The template's name.")),
    responses((status = 200, description = "The template was stored.", content_type = "application/json"))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PUT_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let create = params::boolean(&query, "create")?.unwrap_or(false);
    let parsed = template::parse(&name, &body).map_err(OpenSearchError::from)?;
    blocking(move || {
        if parsed.data_stream.is_some() {
            check_nodes(cluster.as_deref())?;
        }
        let missing = engine.component_templates().missing(&parsed.composed_of)?;
        if !missing.is_empty() {
            return Err(IndexError::of(
                ErrorKind::InvalidIndexTemplateException,
                format!(
                    "index_template [{name}] invalid, cause [index template [{name}] specifies component templates \
                     [{}] that do not exist]",
                    missing.join(", ")
                ),
            ));
        }
        template::hidden::check_composed(&name, &parsed, engine.component_templates())?;
        engine
            .component_templates()
            .check_composed(&name, &parsed)?;
        engine.put_template(&name, parsed, create)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `POST /_index_template/{name}`, the same as `PUT`.
///
/// # Errors
///
/// As `PUT`.
#[utoipa::path(
    post,
    path = "/_index_template/{name}",
    params(("name" = String, Path, description = "The template's name.")),
    responses((status = 200, description = "The template was stored.", content_type = "application/json"))
)]
pub async fn post(
    state: State<Arc<Engine>>,
    cluster: State<Option<Arc<Cluster>>>,
    path: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    put(state, cluster, path, uri, query, body).await
}

/// Handles `GET /_index_template/{name}`: `name` is a comma list of names and `*` globs.
///
/// # Errors
///
/// 404 `resource_not_found_exception` for a missing concrete name.
#[utoipa::path(
    get,
    path = "/_index_template/{name}",
    params(("name" = String, Path, description = "Template names or `*` globs.")),
    responses((status = 200, description = "`index_templates`: the matching templates.", content_type = "application/json"))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(engine, &uri, &query, Some(name)).await
}

/// Handles `GET /_index_template`: every template.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_index_template",
    responses((status = 200, description = "`index_templates`: every template.", content_type = "application/json"))
)]
pub async fn get_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(engine, &uri, &query, None).await
}

/// Handles `GET /_template`: the legacy templates. Edgewit keeps only composable ones (`_index_template`), so there
/// are none, as on an OpenSearch cluster that never had one.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_template",
    responses((status = 200, description = "An empty object: no legacy templates.", content_type = "application/json"))
)]
pub async fn legacy(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    params::check(&uri, &query, GET_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    Ok(render::json(&json!({}), pretty))
}

async fn list(
    engine: Arc<Engine>,
    uri: &Uri,
    query: &[(String, String)],
    names: Option<String>,
) -> Result<Response, Response> {
    params::check(uri, query, GET_PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let found = blocking(move || engine.templates().get(names.as_deref())).await?;
    let templates: Vec<Value> = found
        .iter()
        .map(|(name, template)| json!({"name": name, "index_template": template.render()}))
        .collect();
    Ok(render::json(&json!({"index_templates": templates}), pretty))
}

/// Handles `HEAD /_index_template/{name}`: 200 when it exists, else 404, without a body.
#[utoipa::path(
    head,
    path = "/_index_template/{name}",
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
    match blocking(move || engine.templates().get(Some(&name))).await {
        Ok(found) if !found.is_empty() => {
            bodiless(StatusCode::OK, "application/json; charset=UTF-8")
        }
        Ok(_) => bodiless(StatusCode::NOT_FOUND, "application/json"),
        Err(error) => bodiless(error.status(), "application/json"),
    }
}

/// Handles `DELETE /_index_template/{name}`.
///
/// # Errors
///
/// 404 `index_template_missing_exception`.
#[utoipa::path(
    delete,
    path = "/_index_template/{name}",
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
    blocking(move || engine.delete_template(&name)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
