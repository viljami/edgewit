//! The searches of the workflows: `_plugins/_flow_framework/workflow/_search` and `…/workflow/state/_search`.

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::error::IndexError;
use edgewit_find::{Entry, Finder, table::Table};
use edgewit_flow::{
    registry::{STATES, TEMPLATES},
    template::Template,
};
use serde_json::Value;

use super::{Params, check_on, refused, store};
use crate::{
    error::OpenSearchError,
    ml::{checked, found},
    state::AppState,
};

/// Answers the search `body` over `table`, where OpenSearch has the index `index`.
fn searched<T>(
    body: &Bytes,
    (table, index): (&Table<T>, &'static str),
    pretty: bool,
    show: impl Fn(&str, &T) -> Value,
) -> Result<Response, OpenSearchError> {
    if table.is_unused() {
        return Err(IndexError::not_found(index).into());
    }
    let entries = table.iter().map(|(id, kept)| Entry {
        id: id.clone(),
        source: show(id, kept),
    });
    let finder = Finder {
        what: "workflows",
        prefix: "",
        words: &["name", "description", "error"],
    };
    found(
        body,
        (finder, index),
        (table, &entries.collect::<Vec<_>>()),
        pretty,
    )
}

/// Handles `GET /_plugins/_flow_framework/workflow/_search`: searches the templates.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run, 404 before there was any template.
#[utoipa::path(
    get,
    path = "/_plugins/_flow_framework/workflow/_search",
    responses(
        (status = 200, description = "The templates that match."),
        (status = 400, description = "A search that Edgewit cannot run."),
        (status = 404, description = "There never was a template.")
    )
)]
pub async fn templates(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(|refusal| refused(&refusal, pretty))?;
    let registry = store::read(&state).await;
    let registry = registry.map_err(|refusal| refused(&refusal, pretty))?;
    let table = (&registry.templates, TEMPLATES);
    Ok(searched(&body, table, pretty, |_, template| {
        Template::show(template)
    })?)
}

/// Handles `POST /_plugins/_flow_framework/workflow/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of `GET`.
#[utoipa::path(
    post,
    path = "/_plugins/_flow_framework/workflow/_search",
    responses(
        (status = 200, description = "The templates that match."),
        (status = 400, description = "A search that Edgewit cannot run."),
        (status = 404, description = "There never was a template.")
    )
)]
pub async fn templates_post(
    state: State<AppState>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    templates(state, uri, query, body).await
}

/// Handles `GET /_plugins/_flow_framework/workflow/state/_search`: searches how far the workflows are and what they made.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run, 404 before there was any workflow.
#[utoipa::path(
    get,
    path = "/_plugins/_flow_framework/workflow/state/_search",
    responses(
        (status = 200, description = "The states that match."),
        (status = 400, description = "A search that Edgewit cannot run."),
        (status = 404, description = "There never was a workflow.")
    )
)]
pub async fn states(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(|refusal| refused(&refusal, pretty))?;
    let registry = store::read(&state).await;
    let registry = registry.map_err(|refusal| refused(&refusal, pretty))?;
    let table = (&registry.states, STATES);
    Ok(searched(&body, table, pretty, |id, state| {
        state.show(id, true)
    })?)
}

/// Handles `POST /_plugins/_flow_framework/workflow/state/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of `GET`.
#[utoipa::path(
    post,
    path = "/_plugins/_flow_framework/workflow/state/_search",
    responses(
        (status = 200, description = "The states that match."),
        (status = 400, description = "A search that Edgewit cannot run."),
        (status = 404, description = "There never was a workflow.")
    )
)]
pub async fn states_post(
    state: State<AppState>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    states(state, uri, query, body).await
}
