//! Searches on a rollup index (ADR 0013): the request is written in the source index's terms, rewritten to read the
//! rollup documents (`<field>.date_histogram`, `<field>.min`, …), and the answer is put back in the source's shape,
//! with bucket counts from `rollup._doc_count` and averages weighted by their counts, as OpenSearch's rollup search
//! does.

use serde_json::{Map, Value, json};

use super::{Job, Metric, calendar_ms, fixed_ms};
use crate::{
    error::{ErrorKind, IndexError},
    search::{self as engine_search, SearchResult, Target, request},
};

/// The hidden sub-aggregation that counts a bucket's source documents.
const DOC_COUNT: &str = "__doc_count";
/// A bucket aggregation's size on the rollup index: its buckets are re-ordered by their source counts before the
/// requested size is applied.
const ALL_TERMS: u64 = 10_000;

/// How to put one aggregation's answer back in the source's shape.
#[derive(Debug, Clone, PartialEq)]
enum Plan {
    /// Bucket counts come from the hidden sum; `Some(size)` re-orders terms by count and cuts to `size`.
    Buckets {
        terms_by_count: Option<usize>,
        children: Vec<(String, Plan)>,
    },
    /// `value_count`, read as a sum: shown as an integer.
    Count,
    /// `avg`: the sum under the name, the count under `<name>__count`.
    Avg,
    Plain,
}

fn unsupported(reason: impl Into<String>) -> IndexError {
    IndexError::illegal_argument(reason)
}

/// Runs `body` (with the URL's `size`) on rollup indices whose job is `job`.
///
/// # Errors
///
/// What a rollup search refuses (a size other than 0, a field or aggregation the job does not keep) is an
/// `illegal_argument_exception` on the first index's shard, as OpenSearch fails it; then the errors of a search.
pub fn search(
    targets: &[Target],
    job: &Job,
    body: &[u8],
    url_size: Option<i64>,
) -> Result<SearchResult, IndexError> {
    let first = targets.first().map_or("", |(meta, _)| meta.name.as_str());
    let (body, plans) = rewrite(body, job, url_size).map_err(|err| {
        if err.kind == ErrorKind::IllegalArgumentException {
            err.on_shard(first)
        } else {
            err
        }
    })?;
    let text = body.to_string();
    let node = request::body(text.as_bytes())?;
    let parsed = request::search(node.as_ref(), None, Some(0))?;
    let mut result = engine_search::search(targets, &parsed)?;
    if let Some(aggregations) = &mut result.aggregations {
        finish(aggregations, &plans);
    }
    Ok(result)
}

/// `body` on the rollup index: its query and aggregations on the job's paths, and the plans that turn the answer
/// back into the source's shape. A missing size is OpenSearch's -1.
fn rewrite(
    body: &[u8],
    job: &Job,
    url_size: Option<i64>,
) -> Result<(Value, Vec<(String, Plan)>), IndexError> {
    let mut body: Value = if body.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        serde_json::from_slice(body).map_err(|err| IndexError::parse(err.to_string()))?
    };
    let size = body
        .get("size")
        .and_then(Value::as_i64)
        .or(url_size)
        .unwrap_or(-1);
    if size != 0 {
        return Err(unsupported(format!(
            "Rollup search must have size explicitly set to 0, but found {size}"
        )));
    }
    let Some(object) = body.as_object_mut() else {
        return Err(IndexError::parse("request body must be a JSON object"));
    };
    if let Some(query) = object.get_mut("query") {
        *query = rewrite_query(query, job)?;
    }
    let mut plans = Vec::new();
    for key in ["aggs", "aggregations"] {
        if let Some(Value::Object(aggs)) = object.get_mut(key) {
            plans = rewrite_aggs(aggs, job)?;
        }
    }
    Ok((body, plans))
}

/// The job's dimension on `field` of kind `kind` (any kind for `None`), as its rollup path.
fn dimension(job: &Job, field: &str, kind: Option<&str>) -> Result<String, IndexError> {
    job.dimensions
        .iter()
        .find(|dimension| {
            dimension.source_field() == field && kind.is_none_or(|kind| kind == dimension.kind())
        })
        .map(|dimension| format!("{field}.{}", dimension.kind()))
        .ok_or_else(|| {
            unsupported(format!(
                "The field [{field}] is not a {}dimension of rollup job [{}]",
                kind.map_or(String::new(), |kind| format!("{kind} ")),
                job.id
            ))
        })
}

fn rewrite_query(query: &Value, job: &Job) -> Result<Value, IndexError> {
    let Some((kind, inner)) = query.as_object().and_then(|map| map.iter().next()) else {
        return Ok(query.clone());
    };
    Ok(match kind.as_str() {
        "match_all" | "match_none" => query.clone(),
        "bool" => {
            let mut out = Map::new();
            for (clause, value) in inner.as_object().into_iter().flatten() {
                let value = match value {
                    Value::Array(items) => Value::Array(
                        items
                            .iter()
                            .map(|item| rewrite_query(item, job))
                            .collect::<Result<_, _>>()?,
                    ),
                    Value::Object(_) => rewrite_query(value, job)?,
                    other => other.clone(),
                };
                out.insert(clause.clone(), value);
            }
            json!({ "bool": out })
        }
        "range" | "term" | "terms" => {
            let mut out = Map::new();
            for (field, value) in inner.as_object().into_iter().flatten() {
                let key = if field == "boost" {
                    field.clone()
                } else {
                    dimension(job, field, None)?
                };
                out.insert(key, value.clone());
            }
            json!({ kind: out })
        }
        "exists" => {
            let field = inner["field"].as_str().unwrap_or_default();
            json!({"exists": {"field": dimension(job, field, None)?}})
        }
        _ => {
            return Err(unsupported(format!(
                "The {kind} query is not currently supported in rollups"
            )));
        }
    })
}

/// The job's metric `metric` on `field` as its rollup path.
fn metric(job: &Job, field: &str, metric: Metric) -> Result<String, IndexError> {
    let kept = job
        .metrics
        .iter()
        .filter(|kept| kept.source_field == field)
        .flat_map(|kept| kept.metrics.iter().copied())
        .collect::<Vec<_>>();
    let path = match metric {
        Metric::ValueCount if kept.contains(&Metric::ValueCount) => format!("{field}.value_count"),
        Metric::ValueCount if kept.contains(&Metric::Avg) => format!("{field}.avg.value_count"),
        Metric::Avg if kept.contains(&Metric::Avg) => format!("{field}.avg.sum"),
        other if kept.contains(&other) => format!("{field}.{}", other.name()),
        other => {
            return Err(unsupported(format!(
                "Rollup job [{}] does not keep [{}] for field [{field}]",
                job.id,
                other.name()
            )));
        }
    };
    Ok(path)
}

/// Rewrites every aggregation in `aggs` in place and returns how to finish each.
fn rewrite_aggs(
    aggs: &mut Map<String, Value>,
    job: &Job,
) -> Result<Vec<(String, Plan)>, IndexError> {
    let mut plans = Vec::new();
    let mut added = Map::new();
    for (name, agg) in aggs.iter_mut() {
        let Some(object) = agg.as_object_mut() else {
            continue;
        };
        let children = match object
            .remove("aggs")
            .or_else(|| object.remove("aggregations"))
        {
            Some(Value::Object(mut children)) => {
                let plans = rewrite_aggs(&mut children, job)?;
                Some((children, plans))
            }
            _ => None,
        };
        let Some((kind, body)) = object.iter_mut().next() else {
            continue;
        };
        let field = body["field"].as_str().unwrap_or_default().to_owned();
        let kind = kind.clone();
        let plan = match kind.as_str() {
            "terms" | "date_histogram" | "histogram" => {
                body["field"] = json!(dimension(job, &field, Some(&kind))?);
                if kind == "date_histogram" {
                    check_interval(job, body)?;
                }
                let terms_by_count = if kind == "terms" {
                    let wanted = body["size"].as_u64().unwrap_or(10);
                    match body.get("order") {
                        None => {}
                        Some(order) if order.get("_key").is_some() => {}
                        Some(order) if order.get("_count").is_some_and(|dir| dir == "desc") => {}
                        Some(_) => {
                            return Err(unsupported(
                                "Edgewit orders terms on a rollup index only by _count descending or by _key",
                            ));
                        }
                    }
                    body["size"] = json!(ALL_TERMS.max(wanted));
                    body.get("order")
                        .is_none_or(|order| order.get("_count").is_some())
                        .then(|| usize::try_from(wanted).unwrap_or(usize::MAX))
                } else {
                    None
                };
                let (mut children, child_plans) = children.unwrap_or_default();
                children.insert(
                    DOC_COUNT.to_owned(),
                    json!({"sum": {"field": "rollup._doc_count"}}),
                );
                object.insert("aggs".to_owned(), Value::Object(children));
                Plan::Buckets {
                    terms_by_count,
                    children: child_plans,
                }
            }
            "min" | "max" | "sum" | "value_count" | "avg" => {
                if children.is_some() {
                    return Err(unsupported(format!(
                        "[{kind}] cannot have sub-aggregations"
                    )));
                }
                let wanted = match kind.as_str() {
                    "min" => Metric::Min,
                    "max" => Metric::Max,
                    "sum" => Metric::Sum,
                    "avg" => Metric::Avg,
                    _ => Metric::ValueCount,
                };
                let path = metric(job, &field, wanted)?;
                *agg = json!({"sum": {"field": path}});
                match wanted {
                    Metric::Min => *agg = json!({"min": {"field": path}}),
                    Metric::Max => *agg = json!({"max": {"field": path}}),
                    _ => {}
                }
                match wanted {
                    Metric::ValueCount => Plan::Count,
                    Metric::Avg => {
                        let count = metric(job, &field, Metric::ValueCount)?;
                        added.insert(format!("{name}__count"), json!({"sum": {"field": count}}));
                        Plan::Avg
                    }
                    _ => Plan::Plain,
                }
            }
            other => {
                return Err(unsupported(format!(
                    "The {other} aggregation is not currently supported in rollups"
                )));
            }
        };
        plans.push((name.clone(), plan));
    }
    aggs.extend(added);
    Ok(plans)
}

/// A rollup's buckets can only be merged: the requested interval must be a multiple of the job's.
fn check_interval(job: &Job, body: &Value) -> Result<(), IndexError> {
    let (_, width) = job.date_histogram();
    let requested = body["fixed_interval"]
        .as_str()
        .and_then(fixed_ms)
        .or_else(|| body["calendar_interval"].as_str().and_then(calendar_ms));
    match requested {
        Some(ms) if ms % width == 0 => Ok(()),
        _ => Err(unsupported(format!(
            "Edgewit can aggregate rollup job [{}] only into date histogram intervals that are multiples of its own",
            job.id
        ))),
    }
}

/// Puts the answer back in the source's shape.
fn finish(aggs: &mut Map<String, Value>, plans: &[(String, Plan)]) {
    for (name, plan) in plans {
        match plan {
            Plan::Plain => {}
            Plan::Count => {
                if let Some(agg) = aggs.get_mut(name) {
                    agg["value"] = json!(integer(&agg["value"]));
                }
            }
            Plan::Avg => {
                let count = aggs
                    .remove(&format!("{name}__count"))
                    .map_or(0, |agg| integer(&agg["value"]));
                if let Some(agg) = aggs.get_mut(name) {
                    let sum = agg["value"].as_f64().unwrap_or(0.0);
                    agg["value"] = if count == 0 {
                        Value::Null
                    } else {
                        json!(sum / f64::from(u32::try_from(count).unwrap_or(u32::MAX)))
                    };
                }
            }
            Plan::Buckets {
                terms_by_count,
                children,
            } => {
                if let Some(agg) = aggs.get_mut(name) {
                    finish_buckets(agg, *terms_by_count, children);
                }
            }
        }
    }
}

fn finish_buckets(agg: &mut Value, terms_by_count: Option<usize>, children: &[(String, Plan)]) {
    let Some(buckets) = agg["buckets"].as_array_mut() else {
        return;
    };
    for bucket in buckets.iter_mut() {
        if let Some(object) = bucket.as_object_mut() {
            let count = object
                .remove(DOC_COUNT)
                .map_or(0, |sum| integer(&sum["value"]));
            object.insert("doc_count".to_owned(), json!(count));
            finish(object, children);
        }
    }
    if let Some(size) = terms_by_count {
        buckets.sort_by(|a, b| {
            let count = |bucket: &Value| bucket["doc_count"].as_u64().unwrap_or(0);
            count(b).cmp(&count(a)).then_with(|| key_order(a, b))
        });
        let other: u64 = buckets
            .iter()
            .skip(size)
            .map(|bucket| bucket["doc_count"].as_u64().unwrap_or(0))
            .sum();
        buckets.truncate(size);
        agg["sum_other_doc_count"] = json!(other);
    }
}

/// Ties in count go by key, ascending, as OpenSearch orders them.
fn key_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (&a["key"], &b["key"]) {
        (Value::Number(x), Value::Number(y)) => x
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&y.as_f64().unwrap_or(0.0)),
        (x, y) => x.as_str().unwrap_or("").cmp(y.as_str().unwrap_or("")),
    }
}

/// A sum of counts, which the search renders as a float.
fn integer(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_f64().and_then(|n| format!("{n:.0}").parse().ok()))
        .unwrap_or(0)
}

/// The job that fills every target, when all are rollup indices of jobs with the same dimensions and metrics.
///
/// # Errors
///
/// `illegal_argument_exception` "Not all indices have rollup job" when only some targets are rollup indices or a
/// rollup index has no job.
pub fn job_of(targets: &[Target], jobs: &[Job]) -> Result<Option<Job>, IndexError> {
    let rollups = targets
        .iter()
        .filter(|(meta, _)| meta.settings.rollup_index)
        .count();
    if rollups == 0 {
        return Ok(None);
    }
    let mut found: Option<&Job> = None;
    for (meta, _) in targets {
        let job = jobs
            .iter()
            .find(|job| job.target_index == meta.name)
            .filter(|_| meta.settings.rollup_index)
            .ok_or_else(|| unsupported("Not all indices have rollup job"))?;
        if let Some(first) = found
            && (first.dimensions != job.dimensions || first.metrics != job.metrics)
        {
            return Err(unsupported("Not all indices have the same rollup job"));
        }
        found.get_or_insert(job);
    }
    Ok(found.cloned())
}

#[cfg(test)]
mod tests;
