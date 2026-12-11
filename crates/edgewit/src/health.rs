//! `GET /_cluster/health`: OpenSearch's cluster health API for a single node. Every index is one primary shard; there
//! are no replicas, whatever `number_of_replicas` says, so nothing is unassigned: red while recovering, else green.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::json;

use crate::{error::OpenSearchError, indices::blocking, params, render};

/// The parameters this route accepts besides the global ones.
const ALLOWED: &[&str] = &[
    "wait_for_status",
    "timeout",
    "local",
    "level",
    "cluster_manager_timeout",
];

/// `TimeValue` units, longest suffix first so `ms` is not read as `s`.
const TIME_UNITS: &[&str] = &["nanos", "micros", "ms", "s", "m", "h", "d"];

/// Handles `GET /_cluster/health`. The single node is green once recovery has ended and red before (spec §3 D3),
/// and `wait_for_status` returns at once. The shard counts come from the catalog: one primary per index, active
/// once recovered.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_cluster/health",
    responses((status = 200, description = "Cluster health.", content_type = "application/json"))
)]
pub async fn health(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    validate(&query)?;
    let recovered = engine.is_recovered();
    let count = blocking(move || Ok(engine.catalog().count())).await?;
    let (status, shards, initializing, percent) = if recovered {
        ("green", count, 0, 100.0)
    } else {
        ("red", 0, count, 0.0)
    };
    let body = json!({
        "cluster_name": "edgewit",
        "status": status,
        "timed_out": false,
        "number_of_nodes": 1,
        "number_of_data_nodes": 1,
        "discovered_cluster_manager": true,
        "discovered_master": true,
        "active_primary_shards": shards,
        "active_shards": shards,
        "relocating_shards": 0,
        "initializing_shards": initializing,
        "unassigned_shards": 0,
        "delayed_unassigned_shards": 0,
        "number_of_pending_tasks": 0,
        "number_of_in_flight_fetch": 0,
        "task_max_waiting_in_queue_millis": 0,
        "active_shards_percent_as_number": percent,
    });
    Ok(render::json(&body, pretty))
}

/// Checks the values of the accepted parameters, with OpenSearch's wording.
fn validate(query: &[(String, String)]) -> Result<(), OpenSearchError> {
    let invalid = |name: &str, is_valid: fn(&str) -> bool| {
        params::last(query, name).filter(|value| !is_valid(value))
    };
    if let Some(status) = invalid("wait_for_status", |status| {
        matches!(
            status.to_ascii_lowercase().as_str(),
            "green" | "yellow" | "red"
        )
    }) {
        return Err(OpenSearchError::illegal_argument(format!(
            "unknown cluster health status [{status}]"
        )));
    }
    for name in ["timeout", "cluster_manager_timeout"] {
        if let Some(value) = invalid(name, is_time_value) {
            return Err(OpenSearchError::illegal_argument(format!(
                "failed to parse setting [{name}] with value [{value}] as a time value: unit is missing or unrecognized"
            )));
        }
    }
    params::boolean(query, "local")?;
    if let Some(level) = invalid("level", |level| level == "cluster") {
        return Err(OpenSearchError::illegal_argument(format!(
            "level [{level}] is not supported, only [cluster]"
        )));
    }
    Ok(())
}

/// Whether `value` is an OpenSearch `TimeValue`: `-1`, `0`, or a whole number with a unit, like `5s` or `100ms`.
fn is_time_value(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    value == "-1"
        || value == "0"
        || TIME_UNITS.iter().any(|unit| {
            value
                .strip_suffix(unit)
                .is_some_and(|number| number.trim().parse::<u64>().is_ok())
        })
}
