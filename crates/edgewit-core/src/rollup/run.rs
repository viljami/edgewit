//! One run of a rollup job (ADR 0013): the source's buckets, a page of date buckets at a time, become documents of the
//! target index, one per bucket of every dimension, holding the bucket's document count and metrics. Ids are derived
//! from the bucket's keys, so running a window again replaces its documents instead of adding more.

use std::{sync::Arc, time::Instant};

use serde_json::{Map, Value, json};

use super::{Dimension, Job, Metric, SCHEMA_VERSION, jobs::Stats};
use crate::{
    bulk::{self, Action, Operation, Payload},
    catalog::IndexMeta,
    create_body::CreateBody,
    engine::{Engine, peers::Peers},
    fields,
    if_match::IfMatch,
    mapping::FieldType,
    search::{self, request},
};

/// Terms per window and dimension; a window with more fails the run rather than lose buckets.
const MAX_TERMS: u64 = 10_000;

/// What a run did, and where a continuous job goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    pub stats: Stats,
    /// The first bucket not rolled up yet; `None` when the source holds nothing to roll up.
    pub next_window_start: Option<i64>,
}

/// Rolls up `job`'s source from `from` (the first bucket; `None`: the source's earliest) to the last complete bucket
/// before `now - delay` (continuous), or through the latest document (otherwise).
///
/// # Errors
///
/// The failure reason `_explain` reports.
pub fn run(engine: &Engine, job: &Job, from: Option<i64>, now: i64) -> Result<Outcome, String> {
    let (field, width) = job.date_histogram();
    let offset = bucket_offset(job);
    let floor = |t: i64| (t - offset).div_euclid(width) * width + offset;
    let source = Source::of(engine, &job.source_index)
        .ok_or_else(|| format!("No indices found for [{}]", job.source_index))?;
    ensure_target(engine, job, &source.first)?;
    if let Source {
        peers: Some(peers), ..
    } = &source
    {
        // The other nodes open the target's shards before its documents reach them.
        peers.publish()?;
    }
    let bounds = source.query(
        &json!({"size": 0, "aggs": {"min": {"min": {"field": field}}, "max": {"max": {"field": field}}}}),
    )?;
    let (Some(min), Some(max)) = (
        number(&bounds["min"]["value"]),
        number(&bounds["max"]["value"]),
    ) else {
        return Ok(Outcome {
            stats: Stats::default(),
            next_window_start: from,
        });
    };
    let start = from.unwrap_or_else(|| floor(min));
    let end = if job.continuous {
        floor(now - job.delay.unwrap_or(0))
    } else {
        floor(max) + width
    };
    let mut outcome = Outcome {
        stats: Stats::default(),
        next_window_start: Some(start),
    };
    let mut page = width.saturating_mul(i64::try_from(job.page_size).unwrap_or(1));
    let mut window = start;
    while window < end {
        let window_end = (window.saturating_add(page)).min(end);
        let searched = Instant::now();
        let answer = match source.query(&window_body(job, window, window_end)) {
            // Too much for one search: go on with windows of half as many buckets.
            Err(reason) if page > width && over_limit(&reason) => {
                page = (page / width / 2).max(1) * width;
                continue;
            }
            answer => answer?,
        };
        outcome.stats.search_time_in_millis += elapsed_ms(searched);
        let mut docs = Vec::new();
        buckets(
            job,
            &ordered(job),
            &answer["k0"],
            0,
            &mut Map::new(),
            &mut docs,
        )?;
        outcome.stats.pages_processed += 1;
        outcome.stats.documents_processed += docs.iter().map(|(_, count, _)| count).sum::<u64>();
        let indexed = Instant::now();
        match &source.peers {
            Some(peers) if !docs.is_empty() => {
                outcome.stats.rollups_indexed += docs.len() as u64;
                let docs = docs.into_iter().map(|(id, _, doc)| (id, doc)).collect();
                peers.index(&job.target_index, docs)?;
            }
            _ => write(engine, job, docs, &mut outcome.stats)?,
        }
        outcome.stats.index_time_in_millis += elapsed_ms(indexed);
        window = window_end;
        outcome.next_window_start = Some(window);
    }
    Ok(outcome)
}

/// Calendar weeks start on Monday; 1970-01-01 was a Thursday.
fn bucket_offset(job: &Job) -> i64 {
    match job.dimensions.iter().find_map(|dimension| match dimension {
        Dimension::DateHistogram {
            interval_kind,
            interval,
            ..
        } => Some((interval_kind.as_str(), interval.as_str())),
        _ => None,
    }) {
        Some(("calendar_interval", "1w" | "week")) => 4 * 86_400_000,
        _ => 0,
    }
}

/// Whether a search failed for its number of buckets or the memory they take.
fn over_limit(reason: &str) -> bool {
    reason.contains("too many buckets") || reason.contains("Data too large")
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A date aggregation's value: epoch milliseconds, integral even when rendered as a float.
fn number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().and_then(|n| format!("{n:.0}").parse().ok()))
}

/// What a job reads: this node's shards of the source, or on a node of a cluster the source on every node.
struct Source<'a> {
    expr: &'a str,
    /// The source's first index, whose mappings the target's follow.
    first: IndexMeta,
    targets: Vec<search::Target>,
    peers: Option<Arc<dyn Peers>>,
}

impl<'a> Source<'a> {
    /// `expr`'s indices; `None` when there are none.
    fn of(engine: &Engine, expr: &'a str) -> Option<Self> {
        let peers = engine.peers();
        let (first, targets) = if peers.is_some() {
            let mut names = engine.catalog().resolve(expr).ok()?;
            names.sort();
            (engine.catalog().get(names.first()?)?, Vec::new())
        } else {
            let targets = engine.targets(expr).ok()?;
            (targets.first()?.0.clone(), targets)
        };
        Some(Self {
            expr,
            first,
            targets,
            peers,
        })
    }

    /// Runs an aggregation-only search on the source and returns its `aggregations`.
    fn query(&self, body: &Value) -> Result<Value, String> {
        if let Some(peers) = &self.peers {
            return peers.aggregate(self.expr, body).map(Value::Object);
        }
        let bytes = body.to_string();
        let node = request::body(bytes.as_bytes()).map_err(|err| err.reason)?;
        let request = request::search(node.as_ref(), None, None).map_err(|err| err.reason)?;
        let result = search::search(&self.targets, &request).map_err(|err| err.reason)?;
        Ok(Value::Object(result.aggregations.unwrap_or_default()))
    }
}

/// The job's dimensions with the date histogram first, as the windows nest them: `k0`, `k1`, ….
fn ordered(job: &Job) -> Vec<&Dimension> {
    let (dates, others): (Vec<&Dimension>, Vec<&Dimension>) = job
        .dimensions
        .iter()
        .partition(|dimension| matches!(dimension, Dimension::DateHistogram { .. }));
    dates.into_iter().chain(others).collect()
}

/// The search of one window: `date_histogram`, then each other dimension nested in order, then the metrics.
fn window_body(job: &Job, from: i64, to: i64) -> Value {
    let (field, _) = job.date_histogram();
    let mut inner = Map::new();
    for (i, metric_field) in job.metrics.iter().enumerate() {
        let source = &metric_field.source_field;
        for metric in &metric_field.metrics {
            let (name, agg) = match metric {
                Metric::Min => ("min", "min"),
                Metric::Max => ("max", "max"),
                Metric::Sum | Metric::Avg => ("sum", "sum"),
                Metric::ValueCount => ("value_count", "value_count"),
            };
            inner.insert(format!("m{i}_{name}"), json!({ agg: {"field": source} }));
            if *metric == Metric::Avg {
                inner.insert(
                    format!("m{i}_value_count"),
                    json!({"value_count": {"field": source}}),
                );
            }
        }
    }
    let mut aggs = inner;
    for (depth, dimension) in ordered(job).into_iter().enumerate().rev() {
        let mut agg = match dimension {
            Dimension::DateHistogram {
                interval_kind,
                interval,
                ..
            } => {
                json!({"date_histogram": {"field": field, interval_kind: interval, "min_doc_count": 1}})
            }
            Dimension::Terms { source_field } => {
                json!({"terms": {"field": source_field, "size": MAX_TERMS}})
            }
            Dimension::Histogram {
                source_field,
                interval,
            } => {
                json!({"histogram": {"field": source_field, "interval": interval, "min_doc_count": 1}})
            }
        };
        if !aggs.is_empty() {
            agg["aggs"] = Value::Object(aggs);
        }
        aggs = Map::from_iter([(format!("k{depth}"), agg)]);
    }
    json!({
        "size": 0,
        "query": {"range": {field: {"gte": from, "lt": to, "format": "epoch_millis"}}},
        "aggs": aggs,
    })
}

/// Walks the nested buckets: `keys` holds the dimension keys so far; each leaf becomes `(id, doc_count, source)`.
fn buckets(
    job: &Job,
    dimensions: &[&Dimension],
    agg: &Value,
    depth: usize,
    keys: &mut Map<String, Value>,
    docs: &mut Vec<(String, u64, Value)>,
) -> Result<(), String> {
    let Some(dimension) = dimensions.get(depth) else {
        return Ok(());
    };
    if agg["sum_other_doc_count"].as_u64().unwrap_or(0) > 0 {
        return Err(format!(
            "more than {MAX_TERMS} distinct values of [{}] in one page; lower page_size",
            dimension.source_field()
        ));
    }
    for bucket in agg["buckets"].as_array().map_or(&[][..], Vec::as_slice) {
        let key = match dimension {
            Dimension::Terms { .. }
                if bucket.get("key_as_string").is_some() && bucket["key"].is_number() =>
            {
                bucket["key_as_string"].clone()
            }
            _ => bucket["key"].clone(),
        };
        keys.insert(
            format!("{}.{}", dimension.source_field(), dimension.kind()),
            key,
        );
        if depth + 1 < dimensions.len() {
            buckets(
                job,
                dimensions,
                &bucket[format!("k{}", depth + 1)],
                depth + 1,
                keys,
                docs,
            )?;
        } else {
            docs.push(document(job, keys, bucket));
        }
    }
    Ok(())
}

/// The target document of one leaf bucket.
fn document(job: &Job, keys: &Map<String, Value>, bucket: &Value) -> (String, u64, Value) {
    let count = bucket["doc_count"].as_u64().unwrap_or(0);
    let mut source = Map::new();
    for (path, key) in keys {
        insert(&mut source, path, key.clone());
    }
    for (i, metric_field) in job.metrics.iter().enumerate() {
        let field = &metric_field.source_field;
        let value = |name: &str| bucket[format!("m{i}_{name}")]["value"].clone();
        for metric in &metric_field.metrics {
            match metric {
                Metric::Avg => {
                    insert(&mut source, &format!("{field}.avg.sum"), value("sum"));
                    insert(
                        &mut source,
                        &format!("{field}.avg.value_count"),
                        value("value_count"),
                    );
                }
                other => insert(
                    &mut source,
                    &format!("{field}.{}", other.name()),
                    value(other.name()),
                ),
            }
        }
    }
    insert(&mut source, "rollup._id", json!(job.id));
    insert(&mut source, "rollup._doc_count", json!(count));
    insert(&mut source, "rollup._schema_version", json!(SCHEMA_VERSION));
    let id = format!(
        "{}#{:016x}",
        job.id,
        fnv64(&serde_json::to_string(keys).unwrap_or_default())
    );
    (id, count, Value::Object(source))
}

/// Sets `value` at the dotted `path`, making objects on the way.
fn insert(object: &mut Map<String, Value>, path: &str, value: Value) {
    match path.split_once('.') {
        Some((head, rest)) => {
            let child = object.entry(head).or_insert_with(|| json!({}));
            if let Value::Object(child) = child {
                insert(child, rest, value);
            }
        }
        None => {
            object.insert(path.to_owned(), value);
        }
    }
}

/// FNV-1a: a stable 64-bit hash of a bucket's keys for its document id.
fn fnv64(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Writes a window's documents to the target and refreshes it.
fn write(
    engine: &Engine,
    job: &Job,
    docs: Vec<(String, u64, Value)>,
    stats: &mut Stats,
) -> Result<(), String> {
    if docs.is_empty() {
        return Ok(());
    }
    let operations = docs
        .into_iter()
        .map(|(id, _, source)| Operation {
            action: Action::Index,
            index: job.target_index.clone(),
            id: Some(id),
            payload: Payload::Source(source.to_string()),
            pipeline: None,
            if_match: IfMatch::default(),
            routing: None,
        })
        .collect();
    let items =
        bulk::execute(engine, operations, true, &|_, _| Ok(())).map_err(|err| err.reason)?;
    if let Some(Err(err)) = items
        .iter()
        .map(|item| &item.result)
        .find(|result| result.is_err())
    {
        return Err(format!(
            "indexing into [{}] failed: {}",
            job.target_index, err.reason
        ));
    }
    stats.rollups_indexed += items.len() as u64;
    Ok(())
}

/// Creates the target index when it does not exist, mapped for `job` from the source's field types; an existing
/// target must be a rollup index.
fn ensure_target(engine: &Engine, job: &Job, source: &IndexMeta) -> Result<(), String> {
    if let Some(target) = engine.catalog().get(&job.target_index) {
        return if target.settings.rollup_index {
            Ok(())
        } else {
            Err(format!(
                "Target index [{}] is not a rollup index",
                job.target_index
            ))
        };
    }
    let mut properties = Map::new();
    for dimension in &job.dimensions {
        let path = format!("{}.{}", dimension.source_field(), dimension.kind());
        let kind = match dimension {
            Dimension::DateHistogram { .. } => "date",
            Dimension::Histogram { .. } => "double",
            Dimension::Terms { source_field } => {
                match fields::lookup(&source.mappings, source_field) {
                    Some(FieldType::Date(_)) => "date",
                    Some(FieldType::Boolean) => "boolean",
                    Some(
                        FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte,
                    ) => "long",
                    Some(FieldType::Double | FieldType::Float) => "double",
                    _ => "keyword",
                }
            }
        };
        insert(&mut properties, &mapped(&path), json!({"type": kind}));
    }
    for metric_field in &job.metrics {
        let field = &metric_field.source_field;
        for metric in &metric_field.metrics {
            let typed = |name: &str| match name {
                "value_count" => "long",
                _ => "double",
            };
            if *metric == Metric::Avg {
                for name in ["sum", "value_count"] {
                    let path = mapped(&format!("{field}.avg.{name}"));
                    insert(&mut properties, &path, json!({"type": typed(name)}));
                }
            } else {
                let path = mapped(&format!("{field}.{}", metric.name()));
                insert(
                    &mut properties,
                    &path,
                    json!({"type": typed(metric.name())}),
                );
            }
        }
    }
    for (name, kind) in [
        ("_id", "keyword"),
        ("_doc_count", "long"),
        ("_schema_version", "long"),
    ] {
        insert(
            &mut properties,
            &mapped(&format!("rollup.{name}")),
            json!({"type": kind}),
        );
    }
    let body = json!({"mappings": {"properties": properties}});
    let mut parsed = CreateBody::parse(body.to_string().as_bytes()).map_err(|err| err.reason)?;
    parsed.settings.rollup_index = true;
    // Retention can then expire old summaries (#146): their age is the bucket's start.
    parsed.settings.timestamp_field = job.dimensions.iter().find_map(|dimension| match dimension {
        Dimension::DateHistogram { source_field, .. } => {
            Some(format!("{source_field}.date_histogram"))
        }
        _ => None,
    });
    let mut meta = IndexMeta::new(&job.target_index).map_err(|err| err.to_string())?;
    meta.settings = parsed.settings;
    meta.mappings = parsed.mappings;
    match engine.catalog().create(meta) {
        Err(err) if err.kind != crate::error::ErrorKind::ResourceAlreadyExistsException => {
            Err(err.reason)
        }
        _ => Ok(()),
    }
}

/// A dotted document path as a mapping path: every step but the last is an object's `properties`, and the leaf
/// holds the field's mapping (`a.b` → `a.properties.b`).
fn mapped(path: &str) -> String {
    path.replace('.', ".properties.")
}

#[cfg(test)]
mod tests;
