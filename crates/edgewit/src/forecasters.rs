//! Forecasting (ADR 0511): `_plugins/_forecast`, as OpenSearch's plugin answers it. A forecaster is a detector that says
//! what comes next instead of what was unusual: the definitions, the searches and the jobs are those of
//! [`detectors`](crate::detectors), told that they are for a forecaster. Here are the API's own words.

pub mod advice;
pub mod api;
pub mod jobs;
pub mod listed;
pub mod profile;
pub mod results;
pub mod stats;

use edgewit_detector::definition::Purpose;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    detectors::{GET, ONE, POST, Params, READ, Who},
    documented,
    state::AppState,
};

const PURPOSE: Purpose = Purpose::Forecast;

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&POST, routes!(api::create)))
        .routes(documented(
            &READ,
            routes!(listed::search, listed::search_post),
        ))
        .routes(documented(
            &READ,
            routes!(listed::tasks, listed::tasks_post),
        ))
        .routes(documented(&GET, routes!(listed::count)))
        .routes(documented(&GET, routes!(listed::matches)))
        .routes(documented(&POST, routes!(advice::validate)))
        .routes(documented(&POST, routes!(advice::validate_part)))
        .routes(documented(&POST, routes!(advice::suggest)))
        .routes(documented(
            &ONE,
            routes!(api::get, api::update, api::delete),
        ))
        .routes(documented(&POST, routes!(jobs::start)))
        .routes(documented(&POST, routes!(jobs::stop)))
        .routes(documented(&POST, routes!(jobs::run_once)))
        .routes(documented(
            &READ,
            routes!(profile::profile, profile::profile_post),
        ))
        .routes(documented(
            &READ,
            routes!(profile::profile_part, profile::profile_part_post),
        ))
        .routes(documented(&READ, routes!(results::top, results::top_post)))
        .routes(documented(&GET, routes!(stats::stats)))
        .routes(documented(&GET, routes!(stats::stats_part)))
        .routes(documented(&GET, routes!(stats::stats_of)))
        .routes(documented(&GET, routes!(stats::stats_part_of)))
}
