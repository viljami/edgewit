//! The top searches of a time that is over, from their indices.

use axum::http::Method;
use serde_json::{Value, json};

use super::{
    super::{record::Metric, viewer::Viewer},
    DAY, day_of, index_of,
};
use crate::{
    insights::settings::{self, Sink},
    internal,
    node::Node,
};

/// How many searches are read at most.
const MOST: usize = 500;

/// What is left out of a search that is not shown whole.
const WHOLE_ONLY: [&str; 3] = ["task_resource_usages", "source", "phase_latency_map"];

/// The top searches by `metric` that `viewer` sees from one time to another, or the one with this `id`. None if they are not
/// written to indices, or cannot be read.
pub(in crate::insights) async fn top(
    node: &Node,
    viewer: &Viewer,
    metric: Metric,
    times: (i64, i64),
    (id, is_whole): (Option<&str>, bool),
) -> Vec<Value> {
    if settings::sink(&node.settings) != Sink::Index || !viewer.sees_any() {
        return Vec::new();
    }
    let last = times.1.min(crate::insights::now());
    let indices = indices(times.0, last, settings::days(&node.settings));
    let Ok(api) = node.api.get() else {
        return Vec::new();
    };
    if indices.is_empty() {
        return Vec::new();
    }
    let path = format!(
        "/{}/_search?ignore_unavailable=true&allow_no_indices=true",
        indices.join(",")
    );
    let body = search(viewer, metric, (times.0, last), id, is_whole);
    match internal::send(api, Method::POST, &path, Some(&body)).await {
        Ok(mut answer) => match answer["hits"]["hits"].take() {
            Value::Array(hits) => hits.into_iter().map(record).collect(),
            _ => Vec::new(),
        },
        Err(failed) => {
            tracing::warn!("cannot read the top searches of before: {}", failed.reason);
            Vec::new()
        }
    }
}

/// The indices of the days from `first` to `last`, at most those of the `kept` days before the last.
fn indices(first: i64, last: i64, kept: i64) -> Vec<String> {
    if first > last {
        return Vec::new();
    }
    let first = first.max(last - kept * DAY);
    let days = std::iter::successors(Some(day_of(first)), |day| Some(day + DAY));
    days.take_while(|day| *day <= last).map(index_of).collect()
}

fn record(mut hit: Value) -> Value {
    let mut record = hit["_source"].take();
    if let Some(record) = record.as_object_mut() {
        record.remove("top_n_query");
    }
    record
}

fn search(
    viewer: &Viewer,
    metric: Metric,
    (first, last): (i64, i64),
    id: Option<&str>,
    is_whole: bool,
) -> Value {
    let name = metric.name();
    let wanted = id.map_or_else(
        || json!({"term": {format!("top_n_query.{name}"): true}}),
        |id| json!({"term": {"id": id}}),
    );
    let mut filters = vec![
        json!({"range": {"timestamp": {"gte": first, "lte": last}}}),
        wanted,
    ];
    filters.extend(viewer.query());
    let mut body = json!({
        "size": MOST,
        "timeout": "10s",
        "query": {"bool": {"filter": filters}},
        "sort": [{format!("measurements.{name}.number"): "desc"}],
    });
    if !is_whole {
        body["_source"] = json!({"excludes": WHOLE_ONLY});
    }
    body
}

/// What a search that `shown` tells of cost, or one of its group on average.
pub(in crate::insights) fn value(shown: &Value, metric: Metric) -> u64 {
    let measured = &shown["measurements"][metric.name()];
    let number = measured["number"].as_u64().unwrap_or_default();
    match measured["aggregationType"].as_str() {
        Some("AVERAGE") => number / measured["count"].as_u64().unwrap_or(1).max(1),
        _ => number,
    }
}

#[cfg(test)]
mod tests;
