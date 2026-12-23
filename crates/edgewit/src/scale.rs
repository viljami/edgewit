//! `POST /{index}/_scale` (ADR 0144): leaves an index only the copies that search, so that its writes cost no node
//! anything, and gives it its primary and replicas back. The cluster manager runs the steps that change the index's
//! metadata here; [`crate::cluster::scale`] leads them.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/scale/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, Uri},
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    settings::remote_store,
};
use serde_json::{Map, Value, json};

use crate::{
    indices::{blocking, reject_path},
    params, render,
};

/// The parameters it takes.
const PARAMS: &[&str] = &["timeout", "master_timeout", "cluster_manager_timeout"];

/// The header on which the leading node names the step to run.
pub const STEP: &str = "x-edgewit-scale-step";

/// A step of leaving an index only the copies that search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Checks the request and refuses the index's writes. For an index that gets its other copies back, this is all.
    Prepare,
    /// Every write is in the repository: the other copies go.
    Finish,
    /// Something failed: the index takes writes again.
    Undo,
}

impl Step {
    const ALL: [Self; 3] = [Self::Prepare, Self::Finish, Self::Undo];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Prepare => "prepare",
            Self::Finish => "finish",
            Self::Undo => "undo",
        }
    }

    fn of(headers: &HeaderMap) -> Option<Self> {
        let name = headers.get(STEP)?.to_str().ok()?;
        Self::ALL.into_iter().find(|step| step.name() == name)
    }

    /// Takes the step for `meta`, which is to be `only` searched or not.
    fn take(self, meta: &mut IndexMeta, only: bool) -> Result<(), IndexError> {
        let state = |what: &str| {
            let reason = format!("Index [{}] is {what} in search-only mode", meta.name);
            Err(IndexError::of(ErrorKind::IllegalStateException, reason))
        };
        let blocks = &meta.settings.blocks;
        match self {
            Self::Prepare if only && blocks.is_search_only() => return state("already"),
            Self::Prepare if !only && !blocks.is_search_only() && !blocks.is_scaling() => {
                return state("not");
            }
            Self::Prepare if only && meta.settings.remote_store.is_none() => {
                return Err(IndexError::illegal_argument(format!(
                    "To scale to zero, {} must be enabled for index: {}",
                    remote_store::ENABLED,
                    meta.name
                )));
            }
            _ => {}
        }
        let blocks = &mut meta.settings.blocks;
        match self {
            Self::Prepare if only => blocks.scale(true),
            Self::Prepare => blocks.search_only(false),
            Self::Finish => blocks.search_only(true),
            Self::Undo => blocks.scale(false),
        }
        Ok(())
    }
}

/// Whether the index of a request with `body` is to have only the copies that search.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for any other body than `{"search_only": <boolean>}`.
pub fn search_only(body: &[u8]) -> Result<bool, IndexError> {
    let invalid = |reason: String| {
        let cause = IndexError::of(ErrorKind::ParseException, reason);
        IndexError::illegal_argument("Request body must be valid JSON").with_caused_by(cause)
    };
    if body.is_empty() {
        return Err(invalid("request body is required".to_owned()));
    }
    let body: Map<String, Value> =
        serde_json::from_slice(body).map_err(|err| invalid(err.to_string()))?;
    if let Some(unknown) = body.keys().find(|name| *name != "search_only") {
        return Err(IndexError::illegal_argument(format!(
            "Unknown parameter [{unknown}]. Only [search_only] is allowed."
        )));
    }
    body.get("search_only")
        .ok_or_else(|| IndexError::illegal_argument("Parameter [search_only] is required"))?
        .as_bool()
        .ok_or_else(|| {
            IndexError::illegal_argument(
                "Parameter [search_only] must be a boolean (true or false)",
            )
        })
}

/// Handles `POST /{index}/_scale`: a step of it on the cluster manager.
///
/// # Errors
///
/// 400 for a bad body, an index that is not remote-backed or a node outside a cluster, 404 for a missing index, 500
/// when the index is that way already.
#[utoipa::path(
    post,
    path = "/{index}/_scale",
    params(("index" = String, Path, description = "The name of an index.")),
    responses(
        (status = 200, description = "`acknowledged`.", content_type = "application/json"),
        (status = 400, description = "A bad body, or an index that is not remote-backed."),
        (status = 404, description = "No such index."),
    )
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || {
        let only = search_only(&body)?;
        let step = Step::of(&headers);
        engine.check_searching(only)?;
        if index.contains('*') {
            let reason = format!("Index [{index}] not found");
            return Err(IndexError::illegal_argument(reason));
        }
        engine
            .catalog()
            .update(&[index], |meta| {
                step.unwrap_or(Step::Prepare).take(meta, only)?;
                if step.is_none() {
                    return Err(IndexError::illegal_argument(
                        "only a cluster can leave an index the copies that search: this node runs alone",
                    ));
                }
                Ok(())
            })
    })
    .await?;
    Ok(render::json(&json!({ "acknowledged": true }), pretty))
}

#[cfg(test)]
mod tests;
