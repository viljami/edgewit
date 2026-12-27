//! Models that a client sends in chunks (ADR 0374): `_plugins/_ml/models/_register_meta` says what the model is, and
//! `_plugins/_ml/models/{id}/upload_chunk/{number}` brings a chunk. Both still have their first names too.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{Refusal, model::Registration};
use serde_json::json;

use crate::{
    error::OpenSearchError,
    ml::{
        Params, checked,
        local::{chunks, jobs},
        parse, settings, store,
    },
    render,
    state::AppState,
};

/// Refuses every request while the cluster takes no models from clients.
fn check_on(state: &AppState) -> Result<(), OpenSearchError> {
    if state.node.settings.is_on(settings::VIA_FILE) {
        return Ok(());
    }
    Err(Refusal::bad(
        "To upload custom model from local file, user needs to enable allow_registering_model_via_local_file settings. \
         Otherwise please use opensearch pre-trained models",
    )
    .into())
}

async fn announced(
    state: &AppState,
    (uri, query): (&Uri, &Params),
    body: &[u8],
) -> Result<Response, Response> {
    let pretty = checked(uri, query, &[])?;
    check_on(state)?;
    if body.is_empty() {
        let refusal = Refusal {
            kind: "i_o_exception",
            ..Refusal::status(500, "Model meta request has empty body")
        };
        return Err(OpenSearchError::from(refusal).into());
    }
    let wanted = Registration::announced(&parse(body, "")?).map_err(OpenSearchError::from)?;
    jobs::check(&state.node, &wanted).map_err(OpenSearchError::from)?;
    let function = wanted.source.algorithm();
    let answer = store::change(state, move |registry, at| registry.announce(wanted, at)).await;
    let counts = &state.node.ml.counts;
    counts.count(function, None, "register", answer.is_err());
    Ok(render::json(&answer?, pretty))
}

async fn received(
    state: &AppState,
    (id, number): (String, &str),
    (uri, query): (&Uri, &Params),
    chunk: &[u8],
) -> Result<Response, Response> {
    let pretty = checked(uri, query, &[])?;
    check_on(state)?;
    let number = number
        .parse()
        .map_err(|_| edgewit_core::error::IndexError::number_format(number));
    let number: u32 = number.map_err(OpenSearchError::from)?;
    let registry = store::read(state).await?;
    let is_last = registry
        .check_chunk(&id, number, chunk.len())
        .map_err(OpenSearchError::from)?;
    let kept = chunks::put(&state.node, &id, number, chunk).await;
    kept.map_err(OpenSearchError::from)?;
    if is_last {
        store::change_later(state, move |registry, at| registry.uploaded(&id, at)).await?;
    }
    Ok(render::json(&json!({"status": "Uploaded"}), pretty))
}

/// Handles `POST /_plugins/_ml/models/_register_meta`: says what a model is whose archive comes in chunks.
///
/// # Errors
///
/// 400 for a model that cannot be used, or while the cluster takes none from clients.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/_register_meta",
    responses(
        (status = 200, description = "Its `model_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn meta(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    announced(&state, (&uri, &query), &body).await
}

/// Handles `POST /_plugins/_ml/models/meta`: the first name of `_register_meta`.
///
/// # Errors
///
/// Those of `_register_meta`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/meta",
    responses(
        (status = 200, description = "Its `model_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn old_meta(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    announced(&state, (&uri, &query), &body).await
}

/// Handles `POST /_plugins/_ml/models/{id}/upload_chunk/{number}`: takes a chunk, of at most 10,000,000 bytes.
/// The first has the number 0, and with the last one the model is registered.
///
/// # Errors
///
/// 400 for a number that is none, 500 for a model or a chunk that there is not, as in OpenSearch.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/upload_chunk/{number}",
    params(
        ("id" = String, Path, description = "The model."),
        ("number" = String, Path, description = "The number of the chunk, from 0."),
    ),
    responses(
        (status = 200, description = "The chunk is kept."),
        (status = 400, description = "The number is none."),
        (status = 500, description = "No such model or chunk.")
    )
)]
pub async fn chunk(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    received(&state, (id, &number), (&uri, &query), &body).await
}

/// Handles `POST /_plugins/_ml/models/{id}/chunk/{number}`: the first name of `upload_chunk`.
///
/// # Errors
///
/// Those of `upload_chunk`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/chunk/{number}",
    params(
        ("id" = String, Path, description = "The model."),
        ("number" = String, Path, description = "The number of the chunk, from 0."),
    ),
    responses(
        (status = 200, description = "The chunk is kept."),
        (status = 400, description = "The number is none."),
        (status = 500, description = "No such model or chunk.")
    )
)]
pub async fn old_chunk(
    State(state): State<AppState>,
    Path((id, number)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    received(&state, (id, &number), (&uri, &query), &body).await
}
