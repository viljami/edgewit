//! `GET /_resolve/index/{name}`: the indices and aliases an expression names (OpenSearch Dashboards' index pattern
//! wizard).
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
use edgewit_core::{
    alias::{self, Alias},
    catalog::{Catalog, IndexMeta, States, glob_matches, parts},
};
use serde_json::{Value, json};

use crate::{
    index_options::{self, Closed},
    params, render,
    wildcards::open_by_default,
};

const PARAMS: &[&str] = index_options::OPTIONS;

/// Handles `GET /_resolve/index/{name}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter. A name that is neither an index, an alias nor a data stream is left out, as OpenSearch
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
    // `_all` is a name here, not every index.
    let expr = match name.as_str() {
        "_all" => name,
        _ => open_by_default(&query, &name),
    };
    let expr = index_options::available_or_none(&catalog, &query, &expr, Closed::Kept)?;
    Ok(render::json(&resolve(&catalog, &expr), pretty))
}

fn resolve(catalog: &Catalog, expr: &str) -> Value {
    let all = catalog.list();
    let mut aliases: BTreeMap<&str, (&Alias, BTreeSet<&str>)> = BTreeMap::new();
    for meta in &all {
        for (owner, owned) in alias::owners(meta) {
            for (name, alias) in owned {
                let (_, owners) = aliases.entry(name).or_insert((alias, BTreeSet::new()));
                owners.insert(owner);
            }
        }
    }
    let mut streams: BTreeMap<&str, Vec<&IndexMeta>> = BTreeMap::new();
    for (name, meta) in all.iter().filter_map(|meta| Some((meta.stream()?, meta))) {
        streams.entry(name).or_default().push(meta);
    }
    let mut indices: BTreeSet<&str> = BTreeSet::new();
    let (mut named, mut streamed) = (indices.clone(), indices.clone());
    let stateless =
        |pattern: &str| States::of(pattern).is_some_and(|states| !states.open && !states.closed);
    for part in parts(expr).filter(|part| !stateless(part.text)) {
        let pattern = part.text;
        if part.excluded {
            let glob = pattern.contains('*');
            indices.retain(|name| {
                *name != pattern
                    && !(glob
                        && all
                            .iter()
                            .any(|meta| meta.name == *name && meta.shown_to(pattern)))
            });
            named.retain(|alias| !glob_matches(pattern, alias));
            streamed.retain(|name| !glob_matches(pattern, name));
        } else if pattern.contains('*') {
            indices.extend(
                all.iter()
                    .filter(|meta| meta.shown_to(pattern))
                    .map(|meta| meta.name.as_str()),
            );
            named.extend(
                aliases
                    .iter()
                    .filter(|(name, (alias, _))| alias.shown_to(name, pattern))
                    .map(|(name, _)| *name),
            );
            streamed.extend(
                streams
                    .keys()
                    .copied()
                    .filter(|name| glob_matches(pattern, name)),
            );
        } else if let Some(meta) = all.iter().find(|meta| meta.name == pattern) {
            indices.insert(meta.name.as_str());
        } else if let Some((alias, _)) = aliases.get_key_value(pattern) {
            named.insert(alias);
        } else if let Some((name, _)) = streams.get_key_value(pattern) {
            streamed.insert(name);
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
            let mut attributes = vec![if meta.closed { "closed" } else { "open" }];
            if meta.settings.hidden() {
                attributes.insert(0, "hidden");
            }
            entry["attributes"] = json!(attributes);
            if let Some(stream) = meta.stream() {
                entry["data_stream"] = stream.into();
            }
            entry
        })
        .collect();
    let aliases: Vec<Value> = named
        .iter()
        .filter_map(|name| {
            let (_, owners) = aliases.get(name)?;
            Some(json!({"name": name, "indices": owners}))
        })
        .collect();
    let streams: Vec<Value> = streamed
        .iter()
        .filter_map(|name| {
            let members = streams.get(name)?;
            let backing = members.first()?.data_stream.as_ref()?;
            Some(json!({
                "name": name,
                "backing_indices": members.iter().map(|meta| &meta.name).collect::<Vec<_>>(),
                "timestamp_field": backing.timestamp_field,
            }))
        })
        .collect();
    json!({"indices": indices, "aliases": aliases, "data_streams": streams})
}
