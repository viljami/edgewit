//! Reading transforms: the list of them, one of them, and how far they are.

use std::sync::Weak;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_transform::state::Checkpoints;
use serde_json::{Map, Value, json};

use super::{
    source,
    store::{self, Entry, Stored},
};
use crate::{
    error::OpenSearchError,
    ism::teams::Keeper,
    params,
    plugin_list::{PARAMS, Wanted, named},
    render,
    state::AppState,
};

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /_plugins/_transform`: the transforms whose ids contain `search`, sorted and in pages.
///
/// # Errors
///
/// 400 for a parameter that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_transform",
    params(
        ("search" = Option<String>, Query, description = "What the ids contain, with `*` wildcards."),
        ("from" = Option<i32>, Query, description = "How many to pass over."),
        ("size" = Option<i32>, Query, description = "How many to show, 20 by default."),
        ("sortField" = Option<String>, Query, description = "The field to sort by, such as `transform.updated_at`."),
        ("sortDirection" = Option<String>, Query, description = "`asc` or `desc`.")
    ),
    responses((status = 200, description = "`total_transforms` and `transforms`."))
)]
pub async fn list(
    State(state): State<AppState>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let wanted = Wanted::read(&query, "transform.transform_id.keyword")?;
    let mut stored = store::read(&state.node).await?;
    stored.narrow(&keeper);
    let answer = listed(&wanted, &stored)?;
    Ok(render::json(&answer, pretty))
}

/// The transforms of `stored` that `wanted` asks for.
fn listed(wanted: &Wanted<'_>, stored: &Stored) -> Result<Value, OpenSearchError> {
    let shown = |(id, entry): (&String, &Entry)| (id.clone(), entry.show(id));
    let (total, page) = wanted.of(stored.transforms.iter().map(shown).collect())?;
    Ok(json!({"total_transforms": total, "transforms": page}))
}

/// Handles `GET /_plugins/_transform/{id}`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_transform/{id}",
    params(("id" = String, Path, description = "The transform.")),
    responses(
        (status = 200, description = "The transform."),
        (status = 404, description = "No such transform.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let stored = store::read(&state.node).await?;
    let entry = stored
        .used_by(&keeper, &id)
        .map_err(OpenSearchError::from)?;
    Ok(render::json(&entry.show(&id), pretty))
}

/// Handles `GET /_plugins/_transform/{ids}/_explain`: how far transforms are, by their ids. `null` for one that is not
/// there.
///
/// # Errors
///
/// 400 for a parameter it does not have.
#[utoipa::path(
    get,
    path = "/_plugins/_transform/{id}/_explain",
    params(("id" = String, Path, description = "The transforms, separated by commas, with `*` wildcards.")),
    responses((status = 200, description = "`metadata_id` and `transform_metadata` of each."))
)]
pub async fn explain(
    State(state): State<AppState>,
    Path(ids): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let mut stored = store::read(&state.node).await?;
    stored.narrow(&keeper);
    let mut answer = Map::new();
    let (found, plain) = named(&ids, stored.transforms.keys());
    answer.extend(plain.into_iter().map(|name| (name, Value::Null)));
    for id in found {
        let Some(entry) = stored.transforms.get(id) else {
            continue;
        };
        let newest = newest(&state, entry).await;
        answer.insert(id.clone(), entry.state.explain(id, newest.as_ref()));
    }
    Ok(render::json(&Value::Object(answer), pretty))
}

/// How far the source of `entry` is now, when it is continuous and has run.
async fn newest(state: &AppState, entry: &Entry) -> Option<Checkpoints> {
    if entry.transform["continuous"] != true || entry.state.metadata_id.is_none() {
        return None;
    }
    let source = entry.transform["source_index"].as_str()?;
    let api = state.node.transforms.api.get().and_then(Weak::upgrade)?;
    let indices = source::indices(&state.engine, source);
    let newest = source::newest(&api, &indices).await;
    Some(newest.unwrap_or_default())
}

#[cfg(test)]
mod tests;
