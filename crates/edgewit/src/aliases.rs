//! Index aliases (T-147): `POST /_aliases`, `PUT|POST|DELETE /{index}/_alias/{name}`, and `GET|HEAD` on `/_alias`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/alias/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-alias/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-alias/>

use edgewit_core::settings::{Level, blocks};
use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    alias::{self, Action, Alias},
    catalog::{Catalog, IndexMeta, glob_matches},
    engine::Engine,
};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    index_options::{self, Closed},
    indices::{blocking, bodiless, reject_path},
    params, render,
};

/// Accepted and ignored (ADR 0002): a single node has no cluster manager to wait for.
const UPDATE_PARAMS: &[&str] = &["timeout", "cluster_manager_timeout"];

type Params = Query<Vec<(String, String)>>;

fn acknowledged(pretty: bool) -> Response {
    render::json(&json!({ "acknowledged": true }), pretty)
}

/// Handles `POST /_aliases`: every action in one catalog commit, or none.
///
/// # Errors
///
/// 400 for a refused body or a bad alias name, 404 for a missing index or a remove that finds nothing, 500 for two
/// write indices.
#[utoipa::path(
    post,
    path = "/_aliases",
    responses((status = 200, description = "The actions were applied.", content_type = "application/json"))
)]
pub async fn update(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, UPDATE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let actions = alias::parse_actions(&body).map_err(OpenSearchError::from)?;
    blocking(move || engine.update_aliases(&actions)).await?;
    Ok(acknowledged(pretty))
}

/// Handles `PUT /{index}/_alias/{name}`: adds alias `name` to every index `{index}` resolves to.
///
/// # Errors
///
/// As `POST /_aliases`.
#[utoipa::path(
    put,
    path = "/{index}/_alias/{name}",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "The alias."),
    ),
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path((index, name)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::PUT, uri.path(), &index)?;
    params::check(&uri, &query, UPDATE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    alias::validate_name(&name).map_err(OpenSearchError::from)?;
    let settings = if body.iter().all(u8::is_ascii_whitespace) {
        Alias::default()
    } else {
        let value: Value = serde_json::from_slice(&body).map_err(|err| {
            OpenSearchError::from(edgewit_core::error::IndexError::of(
                edgewit_core::error::ErrorKind::JsonParseException,
                format!("failed to parse the request body: {err}"),
            ))
        })?;
        Alias::parse(&name, &value).map_err(OpenSearchError::from)?
    };
    let action = Action::Add {
        indices: vec![index],
        aliases: vec![name],
        alias: settings,
    };
    blocking(move || engine.update_aliases(&[action])).await?;
    Ok(acknowledged(pretty))
}

/// Handles `POST /{index}/_alias/{name}`, the same as `PUT`.
///
/// # Errors
///
/// As `PUT`.
#[utoipa::path(
    post,
    path = "/{index}/_alias/{name}",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "The alias."),
    ),
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn post(
    state: State<Arc<Engine>>,
    path: Path<(String, String)>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    put(state, path, uri, query, body).await
}

/// Handles `DELETE /{index}/_alias/{name}`: `name` may be a comma list, `*` globs or `_all`.
///
/// # Errors
///
/// 404 for a missing index, or when no alias matched.
#[utoipa::path(
    delete,
    path = "/{index}/_alias/{name}",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "Alias names, `*` wildcards or `_all`."),
    ),
    responses((status = 200, description = "The aliases were removed.", content_type = "application/json"))
)]
pub async fn delete(
    State(catalog): State<Arc<Catalog>>,
    Path((index, name)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    reject_path(&Method::DELETE, uri.path(), &index)?;
    params::check(&uri, &query, UPDATE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || catalog.remove_aliases(&index, &name)).await?;
    Ok(acknowledged(pretty))
}

/// Handles `GET /_alias`: every index, and every data stream that has aliases, with its aliases.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_alias",
    responses((status = 200, description = "Every index and its aliases.", content_type = "application/json"))
)]
pub async fn get_all(
    State(catalog): State<Arc<Catalog>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    lookup(catalog, uri, query, None, None).await
}

/// Handles `GET /_aliases`: every index with its aliases, as `GET /_alias` shows them.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_aliases",
    responses((status = 200, description = "Every index and its aliases.", content_type = "application/json"))
)]
pub async fn get_aliases(
    State(catalog): State<Arc<Catalog>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    lookup(catalog, uri, query, None, None).await
}

/// Handles `GET /_alias/{name}`: the indices with a matching alias, and only those aliases.
///
/// # Errors
///
/// 404, with the aliases that were found, when a concrete name matches no alias.
#[utoipa::path(
    get,
    path = "/_alias/{name}",
    params(("name" = String, Path, description = "Alias names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The indices with these aliases.", content_type = "application/json"))
)]
pub async fn get_named(
    State(catalog): State<Arc<Catalog>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    lookup(catalog, uri, query, None, Some(name)).await
}

/// Handles `GET /{index}/_alias`.
///
/// # Errors
///
/// 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_alias",
    params(("index" = String, Path, description = "Index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The indices and their aliases.", content_type = "application/json"))
)]
pub async fn get_of_index(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    lookup(catalog, uri, query, Some(index), None).await
}

/// Handles `GET /{index}/_alias/{name}`.
///
/// # Errors
///
/// As `GET /_alias/{name}`, and 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_alias/{name}",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "Alias names, `*` wildcards or `_all`."),
    ),
    responses((status = 200, description = "The indices with these aliases.", content_type = "application/json"))
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    Path((index, name)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    lookup(catalog, uri, query, Some(index), Some(name)).await
}

/// Handles `HEAD /_alias/{name}`: 200 when some index has a matching alias, else 404.
#[utoipa::path(
    head,
    path = "/_alias/{name}",
    params(("name" = String, Path, description = "Alias names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The alias exists."), (status = 404, description = "It does not."))
)]
pub async fn head_named(
    State(catalog): State<Arc<Catalog>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Response {
    head_of(find(catalog, &uri, &query, None, Some(name)).await)
}

/// Handles `HEAD /{index}/_alias/{name}`.
#[utoipa::path(
    head,
    path = "/{index}/_alias/{name}",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "Alias names, `*` wildcards or `_all`."),
    ),
    responses((status = 200, description = "The alias exists."), (status = 404, description = "It does not."))
)]
pub async fn head(
    State(catalog): State<Arc<Catalog>>,
    Path((index, name)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Response {
    head_of(find(catalog, &uri, &query, Some(index), Some(name)).await)
}

/// What a lookup found, as HEAD answers it: 200 when it found an alias and missed none, without a body.
fn head_of(found: Result<Found, OpenSearchError>) -> Response {
    match found {
        Ok(found) if found.missing.is_empty() && !found.body.is_empty() => {
            bodiless(StatusCode::OK, "application/json; charset=UTF-8")
        }
        Ok(_) => bodiless(StatusCode::NOT_FOUND, "application/json"),
        Err(error) => bodiless(error.status(), "application/json"),
    }
}

/// The answer of an alias lookup: the `{"<index>": {"aliases": …}}` body, and the concrete names that matched
/// nothing.
struct Found {
    body: Map<String, Value>,
    missing: Vec<String>,
}

/// The aliases of the indices `index` resolves to (all indices when `None`), keeping those `names` matches (all when
/// `None`). With `names`, only indices with a match are shown.
async fn find(
    catalog: Arc<Catalog>,
    uri: &Uri,
    query: &[(String, String)],
    index: Option<String>,
    names: Option<String>,
) -> Result<Found, OpenSearchError> {
    if let Some(index) = &index
        && reject_path(&Method::GET, uri.path(), index).is_err()
    {
        return Err(OpenSearchError::illegal_argument("no handler found"));
    }
    params::check(uri, query, index_options::PARAMS)?;
    let index = index
        .map(|expr| crate::wildcards::hidden_by_default(query, expr))
        .map(|expr| index_options::available_or_none(&catalog, query, &expr, Closed::Kept))
        .transpose()?;
    let metas: Vec<IndexMeta> = blocking(move || {
        let metas = match index {
            Some(expr) => catalog
                .resolve_for_aliases(&expr)?
                .iter()
                .filter_map(|name| catalog.get(name))
                .collect(),
            None => catalog.list(),
        };
        blocks::check(&metas, Level::MetadataRead)?;
        Ok(metas)
    })
    .await?;
    let Some(names) = names else {
        return Ok(Found {
            body: alias::render(&metas, |_| true),
            missing: Vec::new(),
        });
    };
    let patterns: Vec<&str> = names.split(',').collect();
    let mut body = alias::render(&metas, |alias| {
        patterns
            .iter()
            .any(|pattern| *pattern == "_all" || glob_matches(pattern, alias))
    });
    body.retain(|_, value| {
        value["aliases"]
            .as_object()
            .is_some_and(|aliases| !aliases.is_empty())
    });
    let missing = patterns
        .iter()
        .filter(|pattern| **pattern != "_all" && !pattern.contains('*'))
        .filter(|pattern| {
            !metas
                .iter()
                .any(|meta| meta.aliases.contains_key(**pattern))
        })
        .map(|pattern| (*pattern).to_owned())
        .collect();
    Ok(Found { body, missing })
}

/// A lookup as GET answers it: a concrete name that matched nothing makes it OpenSearch's 404
/// `{"error": "alias [x] missing", "status": 404, …}`, with what was found.
async fn lookup(
    catalog: Arc<Catalog>,
    uri: Uri,
    query: Vec<(String, String)>,
    index: Option<String>,
    names: Option<String>,
) -> Result<Response, Response> {
    let pretty = render::is_pretty(&query)?;
    let Found { body, missing } = find(catalog, &uri, &query, index, names).await?;
    if missing.is_empty() {
        return Ok(render::json(&body.into(), pretty));
    }
    let noun = if missing.len() == 1 {
        "alias"
    } else {
        "aliases"
    };
    let mut answer = Map::new();
    answer.insert(
        "error".into(),
        format!("{noun} [{}] missing", missing.join(",")).into(),
    );
    answer.insert("status".into(), 404.into());
    answer.extend(body);
    Err((StatusCode::NOT_FOUND, render::json(&answer.into(), pretty)).into_response())
}
