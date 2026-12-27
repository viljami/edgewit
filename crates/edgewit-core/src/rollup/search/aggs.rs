//! The aggregations of a search on a rollup index, for the documents of a job.

use serde_json::{Map, Value, json};

use super::{
    fields::{Fields, Use},
    refused,
};
use crate::{
    aggs::{pipeline, weights::HIDDEN},
    error::IndexError,
    json_tree::Node,
    rollup::run::DOC_COUNT,
};

/// The metrics that OpenSearch's rollup jobs have.
const METRICS: &[&str] = &["avg", "cardinality", "max", "min", "sum", "value_count"];
/// What OpenSearch keeps of a `terms`; it leaves out the rest, as Edgewit does.
const TERMS: &[&str] = &[
    "collect_mode",
    "exclude",
    "execution_hint",
    "include",
    "min_doc_count",
    "order",
    "shard_min_doc_count",
    "shard_size",
    "show_term_doc_count_error",
    "size",
];
/// What it keeps of a `histogram` or `date_histogram`.
const HISTOGRAM: &[&str] = &[
    "calendar_interval",
    "extended_bounds",
    "fixed_interval",
    "interval",
    "keyed",
    "min_doc_count",
    "offset",
    "order",
];

/// `aggs` with the names that `fields` gives their fields.
///
/// # Errors
///
/// `illegal_argument_exception` for one that no rollup index can answer.
pub fn rewrite(aggs: &Node, fields: &mut Fields<'_>) -> Result<Value, IndexError> {
    let mut rewritten = Map::new();
    for agg in aggs.fields().unwrap_or_default() {
        let parts = agg.value.fields().unwrap_or_default();
        let is_inside = |name: &str| matches!(name, "aggs" | "aggregations");
        let inside = parts.iter().find(|part| is_inside(&part.name));
        let mut kinds = parts.iter();
        let Some(kind) = kinds.find(|part| !is_inside(&part.name) && part.name != "meta") else {
            continue;
        };
        if let Ok(Some(_)) = pipeline::parse(&kind.name, &agg.name, &kind.value) {
            rewritten.insert(agg.name.clone(), agg.value.to_value());
            continue;
        }
        let body = kind.value.to_value();
        let field = body["field"].as_str().unwrap_or("null");
        if let Some(name) = METRICS.iter().find(|name| **name == kind.name) {
            let path = fields.path(field, Use::Metric(name));
            let (values, count) = match *name {
                "avg" => (format!("{path}.sum"), Some(format!("{path}.value_count"))),
                "value_count" => (path.clone(), Some(path)),
                _ => (path, None),
            };
            if let Some(count) = count {
                let hidden = format!("{HIDDEN}{}", agg.name);
                rewritten.insert(hidden, json!({"sum": {"field": count}}));
            }
            rewritten.insert(agg.name.clone(), json!({ *name: {"field": values} }));
            continue;
        }
        let groups = match kind.name.as_str() {
            "terms" => ("terms", TERMS),
            "histogram" => ("histogram", HISTOGRAM),
            "date_histogram" => ("date_histogram", HISTOGRAM),
            other => {
                return Err(refused(format!(
                    "The {other} aggregation is not currently supported in rollups"
                )));
            }
        };
        let mut shown = bucketed(&body, field, groups, fields)?;
        let mut subs = match inside {
            Some(inside) => rewrite(&inside.value, fields)?,
            None => json!({}),
        };
        subs[HIDDEN] = json!({"sum": {"field": DOC_COUNT}});
        shown["aggs"] = subs;
        rewritten.insert(agg.name.clone(), shown);
    }
    Ok(Value::Object(rewritten))
}

/// The aggregation of type `kind` with what it keeps of `body`.
fn bucketed(
    body: &Value,
    field: &str,
    (kind, keeps): (&'static str, &[&str]),
    fields: &mut Fields<'_>,
) -> Result<Value, IndexError> {
    let has = |name: &str| body.get(name).is_some();
    if kind == "date_histogram" && !has("calendar_interval") && !has("fixed_interval") {
        return Err(refused(
            "Invalid interval specified, must be non-null and non-empty",
        ));
    }
    let given = body.as_object().into_iter().flatten();
    let kept = given.filter(|(name, _)| keeps.contains(&name.as_str()));
    let mut kept: Map<String, Value> = kept
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    kept.insert("field".into(), fields.path(field, Use::Groups(kind)).into());
    if kind == "date_histogram"
        && let Some(zone) = fields.zone(field)
    {
        kept.insert("time_zone".into(), zone.into());
    }
    Ok(json!({ kind: kept }))
}
