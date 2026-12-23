//! `PUT /{index}/_block/{block}`: turns one of the index blocks on (ADR 0150), as the setting `index.blocks.{block}`
//! does. Setting it to `false` or `null` lifts the block.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/blocks/>

use std::{cell::RefCell, sync::Arc};

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{engine::Engine, settings::Update};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    indices::{blocking, reject_path},
    params, render,
    settings::change,
};

const PARAMS: &[&str] = &[
    "timeout",
    "master_timeout",
    "cluster_manager_timeout",
    "ignore_unavailable",
    "allow_no_indices",
    params::EXPAND_WILDCARDS,
];

/// Handles `PUT /{index}/_block/{block}`. `indices` lists the indices that did not have the block.
///
/// # Errors
///
/// 400 for a bad parameter or block, 403 when a block of an index refuses a change of its settings, 404 for a missing
/// index.
#[utoipa::path(
    put,
    path = "/{index}/_block/{block}",
    params(
        ("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`."),
        ("block" = String, Path, description = "`write`, `read`, `read_only` or `metadata`."),
    ),
    responses(
        (status = 200, description = "`indices`: each index blocked now.", content_type = "application/json"),
        (status = 400, description = "An unknown block."),
        (status = 403, description = "A block of an index refuses the change."),
    )
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path((index, block)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::PUT, uri.path(), &index)?;
    params::check(&uri, &query, PARAMS)?;
    let index = available_or_none(engine.catalog(), &query, &index, Closed::Kept)?;
    let pretty = render::is_pretty(&query)?;
    let update = Update::block(&block).map_err(OpenSearchError::from)?;
    let blocked = blocking(move || {
        let blocked = RefCell::new(Vec::new());
        change(&engine, &index, &update, |meta, changed| {
            if meta.settings != *changed {
                blocked.borrow_mut().push(meta.name.clone());
            }
        })?;
        Ok(blocked.into_inner())
    })
    .await?;
    let indices: Vec<Value> = blocked
        .iter()
        .map(|name| json!({"name": name, "blocked": true}))
        .collect();
    let body = json!({
        "acknowledged": true,
        "shards_acknowledged": !indices.is_empty(),
        "indices": indices,
    });
    Ok(render::json(&body, pretty))
}
