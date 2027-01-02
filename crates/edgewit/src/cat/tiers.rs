//! `GET /_tier/all`: the indices that move to another tier (ADR 0517), a row each, as a `_cat` API shows them.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/tiering/>

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{engine::Engine, settings::tiering};

use super::columns::TIERS;
use crate::{error::OpenSearchError, params, tiers::RUNNING};

/// Handles `GET /_tier/all`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column, or a tier that is none.
#[utoipa::path(
    get,
    path = "/_tier/all",
    responses((status = 200, description = "The indices that move to another tier, one row each."))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    if let Some(help) = TIERS.check(&uri, &query, &["target", "local"])? {
        return Ok(help);
    }
    let target = match params::last(&query, "target") {
        None | Some("") => None,
        Some("_warm") => Some(tiering::State::Warm),
        Some("_hot") => Some(tiering::State::Hot),
        Some(tier) => {
            let reason = if tier.starts_with('_') {
                "Invalid target tier. Target Tier must be either '_hot' or '_warm'"
            } else {
                "Invalid format. Target Tier must be in the form '_tier'"
            };
            return Err(OpenSearchError::illegal_argument(reason).into());
        }
    };
    let mut moving = engine.catalog().list();
    moving.retain(|meta| {
        let state = meta.settings.tier();
        state.is_moving() && target.is_none_or(|target| target == state.target())
    });
    moving.sort_by(|a, b| a.name.cmp(&b.name));
    TIERS.answer(&query, &moving, |meta, column| {
        let state = meta.settings.tier();
        Some(
            match column {
                "index" => meta.name.as_str(),
                "state" => RUNNING,
                "source" => state.source().name(),
                _ => state.target().name(),
            }
            .into(),
        )
    })
}
