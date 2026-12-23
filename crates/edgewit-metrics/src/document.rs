//! The document a metric's data point becomes: the fields OpenSearch's Data Prepper gives its `metrics-otel-v1` index,
//! so queries and dashboards written for that work here.
//! <https://docs.opensearch.org/latest/data-prepper/pipelines/configuration/processors/otel-metrics/>

use edgewit_core::date_render;
use serde::Serialize;
use serde_json::{Map, Value};

/// Where Data Prepper ends the outermost buckets of a histogram, which have no end.
const NO_BOUND: f64 = 3.402_823_466_385_288_6e38;

/// The `aggregationTemporality` of a value that counts from a start on.
pub(crate) const CUMULATIVE: &str = "AGGREGATION_TEMPORALITY_CUMULATIVE";

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document<'a> {
    #[serde(rename = "@timestamp")]
    pub timestamp: &'a str,
    pub time: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    pub name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub description: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub unit: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attributes: Option<&'a Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrumentation_scope: Option<&'a Value>,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub schema_url: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<&'a Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flags: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exemplars: Vec<Exemplar<'a>>,
    #[serde(flatten)]
    pub measured: Measured,
}

/// What was measured, by the kind of the metric.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
pub enum Measured {
    Gauge {
        value: f64,
    },
    Sum {
        value: f64,
        is_monotonic: bool,
        aggregation_temporality: &'static str,
    },
    Histogram {
        #[serde(flatten)]
        totals: Totals,
        aggregation_temporality: &'static str,
        bucket_counts: usize,
        bucket_counts_list: Vec<u64>,
        explicit_bounds_count: usize,
        explicit_bounds: Vec<f64>,
        buckets: Vec<Bucket>,
    },
    ExponentialHistogram {
        #[serde(flatten)]
        totals: Totals,
        aggregation_temporality: &'static str,
        scale: i32,
        zero_count: u64,
        zero_threshold: f64,
        positive_offset: i32,
        positive: Vec<u64>,
        positive_buckets: Vec<Bucket>,
        negative_offset: i32,
        negative: Vec<u64>,
        negative_buckets: Vec<Bucket>,
    },
    Summary {
        #[serde(flatten)]
        totals: Totals,
        quantiles: Vec<Quantile>,
        quantile_values_count: usize,
    },
}

impl Default for Measured {
    fn default() -> Self {
        Self::Gauge { value: 0.0 }
    }
}

/// What histograms and summaries say of all their measurements.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Totals {
    pub count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// How many measurements lie above `min`, up to `max`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bucket {
    pub min: f64,
    pub max: f64,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Quantile {
    pub quantile: f64,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exemplar<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub span_id: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub trace_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attributes: Option<&'a Map<String, Value>>,
}

/// `nanos` after 1970 as text, `2026-12-23T14:38:03.000000001Z`. None past the year 2262, the last that nanoseconds in 64 bits with a sign can say.
pub(crate) fn instant(nanos: u64) -> Option<String> {
    let nanos = i64::try_from(nanos).ok()?;
    let seconds = date_render::render("yyyy-MM-dd'T'HH:mm:ss", nanos / 1_000_000);
    Some(format!("{seconds}.{:09}Z", nanos % 1_000_000_000))
}

/// The buckets between `bounds` that hold a measurement. An empty one would only cost a document of its own.
pub(crate) fn explicit_buckets(counts: &[u64], bounds: &[f64]) -> Vec<Bucket> {
    let lower = std::iter::once(-NO_BOUND).chain(bounds.iter().copied());
    let upper = bounds.iter().copied().chain(std::iter::once(NO_BOUND));
    lower
        .zip(upper)
        .zip(counts)
        .map(|((min, max), &count)| Bucket { min, max, count })
        .filter(|bucket| bucket.count > 0)
        .collect()
}

/// The buckets of an exponential histogram's positive side that hold a measurement: the one with index `i` lies above
/// `base^i`, up to `base^(i + 1)`, where `base` is `2^(2^-scale)`.
pub(crate) fn exponential_buckets(scale: i32, offset: i32, counts: &[u64]) -> Vec<Bucket> {
    let bound = |index: i64| {
        let power = edgewit_core::aggs::values::to_f64(index) * f64::from(-scale).exp2();
        power.exp2().min(f64::MAX)
    };
    (i64::from(offset)..)
        .zip(counts)
        .filter(|&(_, &count)| count > 0)
        .map(|(index, &count)| Bucket {
            min: bound(index),
            max: bound(index + 1),
            count,
        })
        .collect()
}

#[cfg(test)]
mod tests;
