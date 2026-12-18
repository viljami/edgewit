//! `GET /_resolve/index/{name}`: the indices and aliases an expression names (OpenSearch Dashboards' index pattern
//! wizard). Edgewit has no data streams and no closed indices, so every index is `open` and `data_streams` is empty.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/resolve-index/>

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::catalog::{Catalog, glob_matches};
use serde_json::{Value, json};

use crate::{params, render};

const PARAMS: &[&str] = &["expand_wildcards"];

/// Handles `GET /_resolve/index/{name}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter. A name that is neither an index nor an alias is left out, as OpenSearch
/// does, and `_all` is a name like any other.
#[utoipa::path(
    get,
    path = "/_resolve/index/{name}",
    params(("name" = String, Path, description = "A comma list of index or alias names and `*` wildcards.")),
    responses(
        (status = 200, description = "`indices`, `aliases` and `data_streams` the names match.", content_type = "application/json"),
    )
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    Ok(render::json(&resolve(&catalog, &name), pretty))
}

fn resolve(catalog: &Catalog, expr: &str) -> Value {
    let all = catalog.list();
    let mut aliases: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for meta in &all {
        for alias in meta.aliases.keys() {
            aliases.entry(alias).or_default().insert(&meta.name);
        }
    }
    let (mut indices, mut named) = (BTreeSet::new(), BTreeSet::new());
    for pattern in expr.split(',') {
        if pattern.contains('*') {
            indices.extend(
                all.iter()
                    .filter(|meta| glob_matches(pattern, &meta.name))
                    .map(|meta| meta.name.as_str()),
            );
            named.extend(aliases.keys().filter(|alias| glob_matches(pattern, alias)));
        } else if let Some(meta) = all.iter().find(|meta| meta.name == pattern) {
            indices.insert(meta.name.as_str());
        } else if let Some((alias, _)) = aliases.get_key_value(pattern) {
            named.insert(alias);
        }
    }
    let indices: Vec<Value> = all
        .iter()
        .filter(|meta| indices.contains(meta.name.as_str()))
        .map(|meta| {
            let mut entry = json!({"name": meta.name});
            if !meta.aliases.is_empty() {
                entry["aliases"] = json!(meta.aliases.keys().collect::<Vec<_>>());
            }
            entry["attributes"] = json!(["open"]);
            entry
        })
        .collect();
    let aliases: Vec<Value> = named
        .iter()
        .map(|alias| json!({"name": alias, "indices": aliases.get(*alias)}))
        .collect();
    json!({"indices": indices, "aliases": aliases, "data_streams": []})
}
