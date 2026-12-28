//! `[/{index}]/_search/template`, `[/{index}]/_msearch/template` and `/_render/template[/{id}]`. The first two answer with
//! the searches their templates make, which [`super::layer`] runs.

use std::sync::{Arc, atomic::Ordering};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Uri, header},
    response::{IntoResponse, Response},
};
use edgewit_core::{engine::Engine, error::IndexError, search_template::TemplateRequest};
use serde_json::Value;

use super::{MOST_TEMPLATES, Rendered, check_count};
use crate::{error::OpenSearchError, indices::blocking, msearch, params, render, search};

type Params = Query<Vec<(String, String)>>;

const RENDER_PARAMS: &[&str] = &[];

/// Handles `POST /_search/template`: runs the search that a template makes on every index.
///
/// # Errors
///
/// 400 for a request or a template OpenSearch refuses, 404 for a stored script that there is not, 500 for a template that
/// fails.
#[utoipa::path(
    post,
    path = "/_search/template",
    responses((status = 200, description = "The answer of the search, with its `status`."))
)]
pub async fn search_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    one(engine, &uri, &query, body).await
}

/// Handles `GET /_search/template`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_search/template`.
#[utoipa::path(
    get,
    path = "/_search/template",
    responses((status = 200, description = "The answer of the search, with its `status`."))
)]
pub async fn search_all_get(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    one(engine, &uri, &query, body).await
}

/// Handles `POST /{index}/_search/template`: runs the search that a template makes.
///
/// # Errors
///
/// As `POST /_search/template`.
#[utoipa::path(
    post,
    path = "/{index}/_search/template",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The answer of the search, with its `status`."))
)]
pub async fn search(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    one(engine, &uri, &query, body).await
}

/// Handles `GET /{index}/_search/template`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_search/template`.
#[utoipa::path(
    get,
    path = "/{index}/_search/template",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The answer of the search, with its `status`."))
)]
pub async fn search_get(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    one(engine, &uri, &query, body).await
}

async fn one(
    engine: Arc<Engine>,
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
) -> Result<Response, Response> {
    search::check_params(uri, query)?;
    let search = blocking(move || {
        let request = TemplateRequest::parse(&String::from_utf8_lossy(&body))?;
        request.validate()?;
        request.search(engine.scripts())
    })
    .await?;
    Ok(made(search, Vec::new()))
}

/// The answer that [`super::layer`] takes for the searches in `body`.
fn made(body: String, refused: Vec<(usize, Value)>) -> Response {
    let body = Bytes::from(body);
    let mut answer = (
        [(header::CONTENT_TYPE, "application/json; charset=UTF-8")],
        body.clone(),
    )
        .into_response();
    answer.extensions_mut().insert(Rendered { body, refused });
    answer
}

/// Handles `POST /_msearch/template`: runs the searches that several templates make.
///
/// # Errors
///
/// 400 for a request OpenSearch refuses whole. A template that fails has its error at its place in `responses`.
#[utoipa::path(
    post,
    path = "/_msearch/template",
    responses((status = 200, description = "`responses`: each search's answer or error, with its `status`."))
)]
pub async fn msearch_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    several(engine, &uri, &query, body).await
}

/// Handles `GET /_msearch/template`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_msearch/template`.
#[utoipa::path(
    get,
    path = "/_msearch/template",
    responses((status = 200, description = "`responses`: each search's answer or error, with its `status`."))
)]
pub async fn msearch_all_get(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    several(engine, &uri, &query, body).await
}

/// Handles `POST /{index}/_msearch/template`: `{index}` is the default for headers that name none.
///
/// # Errors
///
/// As `POST /_msearch/template`.
#[utoipa::path(
    post,
    path = "/{index}/_msearch/template",
    params(("index" = String, Path, description = "The default index expression.")),
    responses((status = 200, description = "`responses`: each search's answer or error, with its `status`."))
)]
pub async fn msearch(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    several(engine, &uri, &query, body).await
}

/// Handles `GET /{index}/_msearch/template`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_msearch/template`.
#[utoipa::path(
    get,
    path = "/{index}/_msearch/template",
    params(("index" = String, Path, description = "The default index expression.")),
    responses((status = 200, description = "`responses`: each search's answer or error, with its `status`."))
)]
pub async fn msearch_get(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    several(engine, &uri, &query, body).await
}

async fn several(
    engine: Arc<Engine>,
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
) -> Result<Response, Response> {
    params::check(uri, query, msearch::PARAMS)?;
    let (searches, refused) = blocking(move || {
        let text = String::from_utf8_lossy(&body);
        let mut requests = Vec::new();
        for (header, template) in msearch::pairs(&text)? {
            let request = TemplateRequest::parse(template)?;
            if !request.has_script() {
                return Err(IndexError::illegal_argument("Malformed search template"));
            }
            requests.push((header, request));
        }
        for (_, request) in &requests {
            request.validate()?;
        }
        check_count(requests.len(), MOST_TEMPLATES.load(Ordering::Relaxed))?;
        let (mut searches, mut refused) = (String::new(), Vec::new());
        for (at, (header, request)) in requests.iter().enumerate() {
            match request.search(engine.scripts()) {
                Ok(search) => {
                    searches.push_str(header);
                    searches.push('\n');
                    searches.push_str(&search);
                    searches.push('\n');
                }
                Err(error) => refused.push((at, OpenSearchError::from(error).body())),
            }
        }
        if searches.is_empty() {
            return Err(IndexError::validation("no requests added"));
        }
        Ok((searches, refused))
    })
    .await?;
    Ok(made(searches, refused))
}

/// Handles `POST /_render/template`: the template with its values, as text and unchecked.
///
/// # Errors
///
/// As `POST /_search/template`.
#[utoipa::path(
    post,
    path = "/_render/template",
    responses((status = 200, description = "`template_output`: what the template writes.", content_type = "application/json"))
)]
pub async fn render(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    rendered(engine, &uri, &query, body, None).await
}

/// Handles `GET /_render/template`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_search/template`.
#[utoipa::path(
    get,
    path = "/_render/template",
    responses((status = 200, description = "`template_output`: what the template writes.", content_type = "application/json"))
)]
pub async fn render_get(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    rendered(engine, &uri, &query, body, None).await
}

/// Handles `POST /_render/template/{id}`: the stored script `id` with the values of the body.
///
/// # Errors
///
/// As `POST /_search/template`.
#[utoipa::path(
    post,
    path = "/_render/template/{id}",
    params(("id" = String, Path, description = "The id of a stored script.")),
    responses((status = 200, description = "`template_output`: what the template writes.", content_type = "application/json"))
)]
pub async fn render_stored(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    rendered(engine, &uri, &query, body, Some(id)).await
}

/// Handles `GET /_render/template/{id}`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_search/template`.
#[utoipa::path(
    get,
    path = "/_render/template/{id}",
    params(("id" = String, Path, description = "The id of a stored script.")),
    responses((status = 200, description = "`template_output`: what the template writes.", content_type = "application/json"))
)]
pub async fn render_stored_get(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    rendered(engine, &uri, &query, body, Some(id)).await
}

async fn rendered(
    engine: Arc<Engine>,
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
    id: Option<String>,
) -> Result<Response, Response> {
    params::check(uri, query, RENDER_PARAMS)?;
    let is_pretty = render::is_pretty(query)?;
    let text = blocking(move || {
        let mut request = TemplateRequest::parse(&String::from_utf8_lossy(&body))?;
        if let Some(id) = id {
            request = request.of_stored(&id);
        }
        request.validate()?;
        request.render(engine.scripts())
    })
    .await?;
    // The text stands in the answer as it is, also when it is no JSON.
    let body = if is_pretty {
        format!("{{\n  \"template_output\":{text}\n}}\n")
    } else {
        format!("{{\"template_output\":{text}}}")
    };
    Ok((
        [(header::CONTENT_TYPE, "application/json; charset=UTF-8")],
        body,
    )
        .into_response())
}
