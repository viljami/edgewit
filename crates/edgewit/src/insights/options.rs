//! `GET` and `PUT /_insights/settings` (ADR 0413): the cluster settings of the top searches under shorter names.

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::error::{ErrorKind, IndexError};
use serde_json::{Map, Value, json};

use super::{record::Metric, settings};
use crate::{cluster_settings, error::OpenSearchError, node::Node, params, render};

/// The names of a metric's settings, in the order of [`settings::names`].
const NAMES: [&str; 3] = ["enabled", "top_n_size", "window_size"];

/// The settings of other groups: how similar searches are put together, and where the top ones of a window go.
const OTHERS: [(&str, &[&str]); 2] = [
    ("grouping", &["group_by"]),
    ("exporter", &["type", "delete_after_days"]),
];

/// Handles `GET /_insights/settings`.
///
/// # Errors
///
/// 400 for a parameter that it does not have.
#[utoipa::path(
    get,
    path = "/_insights/settings",
    responses((status = 200, description = "`persistent`: the settings of the top searches."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let mut shown: Map<String, Value> = Metric::ALL
        .into_iter()
        .map(|metric| (metric.name().to_owned(), of(&node, metric)))
        .collect();
    shown.insert(
        "grouping".to_owned(),
        json!({"group_by": node.settings.value(settings::GROUP_BY)}),
    );
    shown.insert(
        "exporter".to_owned(),
        json!({
            "type": node.settings.value(settings::SINK),
            "delete_after_days": settings::days(&node.settings),
        }),
    );
    let answer = json!({"persistent": shown});
    Ok(render::json(&answer, render::is_pretty(&query)?))
}

/// Handles `GET /_insights/settings/{metric_type}`; nothing for a metric that is none.
///
/// # Errors
///
/// 400 for a parameter that it does not have.
#[utoipa::path(
    get,
    path = "/_insights/settings/{metric_type}",
    params(("metric_type" = String, Path, description = "`latency`, `cpu` or `memory`.")),
    responses((status = 200, description = "`persistent`: the settings of one metric."))
)]
pub async fn of_metric(
    State(node): State<Arc<Node>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let metric = Metric::named(&name.to_lowercase());
    let shown = metric.map_or_else(
        || json!({}),
        |metric| json!({metric.name(): of(&node, metric)}),
    );
    let answer = json!({"persistent": shown});
    Ok(render::json(&answer, render::is_pretty(&query)?))
}

fn of(node: &Node, metric: Metric) -> Value {
    let [enabled, size, window] = settings::names(metric);
    let store = &node.settings;
    json!({
        "enabled": store.is_on(enabled),
        "top_n_size": store.value(size).parse().unwrap_or(0_u64),
        "window_size": store.value(window),
    })
}

/// Handles `PUT /_insights/settings`: sets those that the body names, as persistent and as transient settings. A refused one
/// changes nothing.
///
/// # Errors
///
/// 400 for a body without settings, and for a value that cannot be.
#[utoipa::path(
    put,
    path = "/_insights/settings",
    responses(
        (status = 200, description = "`acknowledged`."),
        (status = 400, description = "No settings, or a refused value; nothing was changed.")
    )
)]
pub async fn put(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let changes = changes(&body)?;
    let changes = json!({"persistent": changes, "transient": changes});
    let changes = Bytes::from(changes.to_string());
    cluster_settings::put(State(node), uri, Query(Vec::new()), changes).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// The cluster settings that `body` sets.
fn changes(body: &[u8]) -> Result<Map<String, Value>, OpenSearchError> {
    let body: Value = if body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(body).map_err(|error| {
            let reason = format!("failed to parse the request body: {error}");
            IndexError::of(ErrorKind::JsonParseException, reason)
        })?
    };
    let mut changes = Map::new();
    let metrics = Metric::ALL.map(|metric| (metric.name(), NAMES.as_slice()));
    for (group, names) in metrics.into_iter().chain(OTHERS) {
        let Some(given) = body.get(group) else {
            continue;
        };
        let given = given.as_object().ok_or_else(|| {
            let reason = format!("[{group}] must be an object, but was [{given}]");
            OpenSearchError::illegal_argument(reason)
        })?;
        for name in names {
            match given.get(*name) {
                None => {}
                Some(Value::Null) => {
                    let reason = format!("[{group}.{name}] must have a value");
                    return Err(OpenSearchError::illegal_argument(reason));
                }
                Some(value) => {
                    let setting = format!("search.insights.top_queries.{group}.{name}");
                    changes.insert(setting, value.clone());
                }
            }
        }
    }
    if changes.is_empty() {
        let reason = "Validation Failed: 1: no settings to update;";
        return Err(IndexError::of(ErrorKind::ActionRequestValidationException, reason).into());
    }
    Ok(changes)
}
