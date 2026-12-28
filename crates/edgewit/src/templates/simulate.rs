//! `POST /_index_template/_simulate_index/{index}` and `POST /_index_template/_simulate[/{name}]`: what templates give an
//! index, without making one (ADR 0256).
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    id,
    template::{self, IndexTemplate, simulate::Asked},
};
use serde_json::json;

use super::{Params, validate};
use crate::{indices::blocking, params, render};

const PARAMS: &[&str] = &["cluster_manager_timeout"];
/// Accepted with a body, whose template is not stored: they change nothing.
const BODY_PARAMS: &[&str] = &["cluster_manager_timeout", "create", "cause"];

/// Handles `POST /_index_template/_simulate_index/{index}`: what an index of this name would get, with the body's template
/// among the others if there is one.
///
/// # Errors
///
/// 400 for a template that `PUT /_index_template` refuses.
#[utoipa::path(
    post,
    path = "/_index_template/_simulate_index/{index}",
    params(("index" = String, Path, description = "The name of an index, which need not exist.")),
    responses((status = 200, description = "`template`: the settings, mappings and aliases; `overlapping`: the other \
        templates that match some of the same names. Empty when no template matches.", content_type = "application/json"))
)]
pub async fn index(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    run(
        engine,
        uri,
        query,
        body,
        None,
        "simulate_index_template",
        |given| Some(Asked::Index(index, given)),
    )
    .await
}

/// Handles `POST /_index_template/_simulate/{name}`: what the stored template gives, or the body's in
/// its place.
///
/// # Errors
///
/// As [`index`], and 400 for a template that is not stored.
#[utoipa::path(
    post,
    path = "/_index_template/_simulate/{name}",
    params(("name" = String, Path, description = "The template's name.")),
    responses((status = 200, description = "As `_simulate_index`.", content_type = "application/json"))
)]
pub async fn stored(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let called = Some(name.clone());
    run(
        engine,
        uri,
        query,
        body,
        called,
        "simulate_template",
        |given| {
            Some(match given {
                Some((name, template)) => Asked::Given(name, template),
                None => Asked::Stored(name),
            })
        },
    )
    .await
}

/// Handles `POST /_index_template/_simulate`: what the template in the body gives.
///
/// # Errors
///
/// As [`index`], and 400 without a body.
#[utoipa::path(
    post,
    path = "/_index_template/_simulate",
    responses((status = 200, description = "As `_simulate_index`.", content_type = "application/json"))
)]
pub async fn given(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    run(
        engine,
        uri,
        query,
        body,
        None,
        "simulate_template",
        |given| given.map(|(name, template)| Asked::Given(name, template)),
    )
    .await
}

/// Answers what `ask` makes of the body's template, which is called `called`, or `kind` and a random id.
async fn run(
    engine: Arc<Engine>,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
    called: Option<String>,
    kind: &str,
    ask: impl FnOnce(Option<(String, IndexTemplate)>) -> Option<Asked> + Send + 'static,
) -> Result<Response, Response> {
    let allowed = if body.is_empty() { PARAMS } else { BODY_PARAMS };
    params::check(&uri, &query, allowed)?;
    let pretty = render::is_pretty(&query)?;
    let create = params::boolean(&query, "create")?.unwrap_or(false);
    let kind = kind.to_owned();
    let found = blocking(move || {
        let given = if body.is_empty() {
            None
        } else {
            let name = match called {
                Some(name) => name,
                None => format!("{kind}_{}", id::generate()?.to_lowercase()),
            };
            let template = template::parse(&name, &body)?;
            if create && engine.templates().get(Some(&name)).is_ok() {
                let reason = format!("index template [{name}] already exists");
                return Err(IndexError::illegal_argument(reason));
            }
            validate(&engine, &name, &template)?;
            Some((name, template))
        };
        let asked = ask(given).ok_or_else(|| {
            IndexError::validation(
                "either index name or index template body must be specified for simulation",
            )
        })?;
        engine.simulate_template(asked)
    })
    .await?;
    Ok(render::json(&found.unwrap_or_else(|| json!({})), pretty))
}
