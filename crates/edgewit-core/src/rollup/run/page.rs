//! One page of a rollup job's buckets: the search that finds them, and the documents they become.

use serde_json::{Map, Value, json};

use crate::{
    aggs::distinct::SKETCH,
    rollup::{Dimension, Job, Metric, MetricField, SCHEMA_VERSION, metric::THRESHOLD},
};

/// The count of a rollup document's own documents.
pub const DOC_COUNT: &str = "rollup._doc_count";

/// A document of the target.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub id: String,
    pub routing: Option<String>,
    pub source: Value,
}

/// Where the source has what the job reads: in fields of its own, or, in a rollup index, in those of an earlier job.
#[derive(Debug, Clone, Copy)]
pub struct Reads {
    pub rolled_up: bool,
}

impl Reads {
    pub fn dimension(self, dimension: &Dimension) -> String {
        let field = dimension.source_field();
        if self.rolled_up {
            format!("{field}.{}", dimension.kind())
        } else {
            field.to_owned()
        }
    }

    /// The fields that `metric` of `field` is made of.
    pub fn metrics(self, field: &str, metric: Metric) -> Vec<String> {
        if self.rolled_up {
            let parts = parts(metric).iter();
            parts.map(|part| format!("{field}.{part}")).collect()
        } else {
            vec![field.to_owned()]
        }
    }

    /// The aggregation of `field` for `metric` whose value the target has as `field.name`.
    fn metric(self, field: &str, metric: Metric, name: &str) -> Value {
        let kind = match name {
            "min" | "max" => name,
            "value_count" | "avg.value_count" if !self.rolled_up => "value_count",
            _ => "sum",
        };
        let field = if self.rolled_up {
            format!("{field}.{name}")
        } else {
            field.to_owned()
        };
        if let Metric::Cardinality {
            precision_threshold,
        } = metric
        {
            return json!({metric.name(): {"field": field, THRESHOLD: precision_threshold}});
        }
        json!({ kind: {"field": field} })
    }
}

impl MetricField {
    /// The metrics with each of the names under which the target keeps them.
    pub(super) fn parts(&self) -> impl Iterator<Item = (Metric, &'static str)> {
        let metrics = self.metrics.iter();
        metrics.flat_map(|metric| parts(*metric).iter().map(|part| (*metric, *part)))
    }
}

/// The names under which the target keeps `metric`.
fn parts(metric: Metric) -> &'static [&'static str] {
    match metric {
        Metric::Min => &["min"],
        Metric::Max => &["max"],
        Metric::Sum => &["sum"],
        Metric::Avg => &["avg.sum", "avg.value_count"],
        Metric::ValueCount => &["value_count"],
        Metric::Cardinality { .. } => &["hll"],
    }
}

/// The search of the page of at most `size` buckets that comes after `after`, in the times `window` alone when the job
/// goes window by window.
pub fn body(
    job: &Job,
    reads: Reads,
    window: Option<(i64, i64)>,
    size: u64,
    after: Option<&Value>,
) -> Value {
    let sources: Vec<Value> = job
        .dimensions
        .iter()
        .map(|dimension| json!({ dimension.path(): source(dimension, reads) }))
        .collect();
    let mut aggs = Map::new();
    for field in &job.metrics {
        for (metric, part) in field.parts() {
            let name = format!("{}.{part}", field.source_field);
            let agg = reads.metric(&field.source_field, metric, part);
            aggs.insert(named(metric, &name), agg);
        }
    }
    if reads.rolled_up {
        aggs.insert("count".to_owned(), json!({"sum": {"field": DOC_COUNT}}));
    }
    let mut composite = json!({"size": size, "sources": sources});
    if let Some(after) = after {
        composite["after"] = after.clone();
    }
    let mut pages = json!({ "composite": composite });
    if !aggs.is_empty() {
        pages["aggs"] = Value::Object(aggs);
    }
    let mut body = json!({"size": 0, "track_total_hits": false, "aggs": {"pages": pages}});
    if let (Some((from, to)), Some(dates)) = (window, job.dimensions.first()) {
        let within = json!({"gte": from, "lt": to, "format": "epoch_millis"});
        body["query"] = json!({"range": {reads.dimension(dates): within}});
    }
    body
}

/// The name of the aggregation for `metric` whose value goes to `path`: it has no brackets, which the name of a field may
/// have.
fn named(metric: Metric, path: &str) -> String {
    let name = path.replace(['[', ']', '>'], "_");
    match metric {
        Metric::Cardinality { .. } => format!("{SKETCH}{name}"),
        _ => name,
    }
}

fn source(dimension: &Dimension, reads: Reads) -> Value {
    let mut source = json!({"field": reads.dimension(dimension), "missing_bucket": true});
    match dimension {
        Dimension::DateHistogram {
            interval_kind,
            interval,
            timezone,
            ..
        } => {
            source[interval_kind] = json!(interval);
            source["time_zone"] = json!(timezone.as_deref().unwrap_or("UTC"));
        }
        Dimension::Histogram { interval, .. } => source["interval"] = json!(interval),
        Dimension::Terms { .. } => {}
    }
    json!({ dimension.kind(): source })
}

/// The document of `bucket`, and how many documents it stands for.
pub fn document(job: &Job, reads: Reads, bucket: &Value) -> (Document, u64) {
    let count = if reads.rolled_up {
        whole(&bucket["count"]["value"])
    } else {
        bucket["doc_count"].as_u64().unwrap_or(0)
    };
    let keys = &bucket["key"];
    let mut source = keys.as_object().cloned().unwrap_or_default();
    for field in &job.metrics {
        for (metric, part) in field.parts() {
            let name = format!("{}.{part}", field.source_field);
            let value = bucket[named(metric, &name)]["value"].clone();
            source.insert(name, value);
        }
    }
    source.insert("rollup._id".to_owned(), json!(job.id));
    source.insert(DOC_COUNT.to_owned(), json!(count));
    source.insert("rollup._schema_version".to_owned(), json!(SCHEMA_VERSION));
    let document = Document {
        id: format!("{}#{:016x}", job.id, fnv64(&keys.to_string())),
        routing: routing(job, keys),
        source: Value::Object(source),
    };
    (document, count)
}

/// The value of the `routing_field`, when the bucket has one.
fn routing(job: &Job, keys: &Value) -> Option<String> {
    let field = job.routing_field.as_ref()?;
    let routes = |dimension: &&Dimension| matches!(dimension, Dimension::Terms { source_field, .. } if source_field == field);
    let dimension = job.dimensions.iter().find(routes)?;
    match &keys[dimension.path()] {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// A count that an aggregation shows as a decimal.
fn whole(value: &Value) -> u64 {
    let shown = value.as_f64().map(|count| format!("{count:.0}"));
    shown.and_then(|count| count.parse().ok()).unwrap_or(0)
}

/// FNV-1a: a stable 64-bit hash of a bucket's keys for its document id.
fn fnv64(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests;
