//! `GET` and `PUT /{index}/_settings` for a multi-target expression (spec §4, ADR 0012).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-settings/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-settings/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    catalog::{Catalog, IndexMeta, glob_matches},
    engine::Engine,
    error::IndexError,
    setting::flatten,
    settings::{IndexSettings, Update, defaults::missing_from},
};
use serde_json::{Map, json};

use crate::{
    cluster_settings::shape,
    error::OpenSearchError,
    index_options,
    indices::{blocking, reject_path},
    params, render,
    security::restrictions::Reader,
};

/// The parameters `GET /{index}/_settings` accepts beside the index options.
const GET_PARAMS: &[&str] = &["flat_settings", "include_defaults"];

/// Handles `GET /{index}/_settings`: each resolved index's settings, as `GET /{index}` shows them, and with
/// `include_defaults=true` the defaults of the settings it was not given.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `flat_settings`, `include_defaults` or `?pretty`; a 404 when a
/// concrete name does not exist.
#[utoipa::path(
    get,
    path = "/{index}/_settings",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "Each index's settings.", content_type = "application/json"))
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    settings(catalog, index, None, &uri, &query).await
}

/// Handles `GET /{index}/_settings/{name}`: the settings whose full dotted names match `name`, a comma list of
/// names or `*` wildcards. An index with none of them is left out.
///
/// # Errors
///
/// As `GET /{index}/_settings`.
#[utoipa::path(
    get,
    path = "/{index}/_settings/{name}",
    params(
        ("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "A comma list of setting names or `*` wildcards."),
    ),
    responses((status = 200, description = "Each index's matching settings.", content_type = "application/json"))
)]
pub async fn get_named(
    State(catalog): State<Arc<Catalog>>,
    Path((index, name)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    settings(catalog, index, Some(name), &uri, &query).await
}

/// Handles `GET /{index}/_setting/{name}`, the same as with `_settings`.
///
/// # Errors
///
/// As `GET /{index}/_settings`.
#[utoipa::path(
    get,
    path = "/{index}/_setting/{name}",
    params(
        ("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "A comma list of setting names or `*` wildcards."),
    ),
    responses((status = 200, description = "Each index's matching settings.", content_type = "application/json"))
)]
pub async fn get_named_singular(
    catalog: State<Arc<Catalog>>,
    path: Path<(String, String)>,
    uri: Uri,
    query: Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    get_named(catalog, path, uri, query).await
}

async fn settings(
    catalog: Arc<Catalog>,
    index: String,
    names: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &[GET_PARAMS, index_options::PARAMS].concat())?;
    let pretty = render::is_pretty(query)?;
    let flat = params::boolean(query, "flat_settings")?.unwrap_or(false);
    let with_defaults = params::boolean(query, "include_defaults")?.unwrap_or(false);
    // No setting names a field.
    let indices = index_options::metadata(catalog, Reader::new(None), query, &index).await?;
    let patterns: Option<Vec<&str>> = names.as_deref().map(|names| names.split(',').collect());

    let mut body = Map::new();
    for meta in &indices {
        let mut all = Map::new();
        flatten("", &edgewit_core::render::index(meta)["settings"], &mut all);
        let mut defaults = missing_from(&all);
        if let Some(patterns) = &patterns {
            for settings in [&mut all, &mut defaults] {
                settings.retain(|key, _| patterns.iter().any(|pattern| glob_matches(pattern, key)));
            }
            if all.is_empty() && !with_defaults {
                continue;
            }
        }
        let mut shown = json!({ "settings": shape(&all, flat) });
        if with_defaults {
            shown["defaults"] = shape(&defaults, flat);
        }
        body.insert(meta.name.clone(), shown);
    }
    Ok(render::json(&body.into(), pretty))
}

/// Handles `PUT /{index}/_settings`: applies the body to every resolved index in one catalog commit, and answers
/// only after it. A refused body or setting changes nothing. A new `refresh_interval` applies from the next
/// scheduler tick, a new `data.retention` from the next sweep.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a non-boolean `?pretty`, a refused body, an unknown setting or one fixed at
/// creation; a 404 when a concrete name does not exist; a 500 when the commit fails.
#[utoipa::path(
    put,
    path = "/{index}/_settings",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses(
        (status = 200, description = "The settings were changed.", content_type = "application/json"),
        (status = 400, description = "A refused body or setting; nothing was changed."),
        (status = 404, description = "A concrete name does not exist; nothing was changed."),
    )
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::PUT, uri.path(), &index)?;
    params::check(&uri, &query, index_options::OPTIONS)?;
    let pretty = render::is_pretty(&query)?;
    let update = Update::from_body(&body).map_err(OpenSearchError::from)?;
    let index = index_options::needed(engine.catalog(), &query, &index)?;
    blocking(move || change(&engine, &index, &update, |_, _| ())).await?;
    Ok(render::json(&json!({ "acknowledged": true }), pretty))
}

/// Applies `update` to every index `expr` resolves to, or to none, and shows each index before the change and its new
/// settings to `see`.
///
/// # Errors
///
/// Those of [`Catalog::update_resolved`] and [`Engine::check_blocking`].
pub(crate) fn change(
    engine: &Engine,
    expr: &str,
    update: &Update,
    see: impl Fn(&IndexMeta, &IndexSettings),
) -> Result<Vec<String>, IndexError> {
    let catalog = engine.catalog();
    engine.check_blocking(update.blocks())?;
    engine.check_searching(update.searches())?;
    crate::security::audit::compliance::index_settings_changed(expr, catalog, update.entries());
    catalog.update_resolved(expr, update.level(), |meta| {
        let before = meta.clone();
        meta.update_settings(update)?;
        see(&before, &meta.settings);
        Ok(())
    })
}
