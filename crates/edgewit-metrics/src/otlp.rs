//! OpenTelemetry's metrics as OTLP sends them, in protobuf ([`proto`]) or JSON ([`json`]). A message holds the ones
//! below it as they came (`P`), so a request is taken apart one data point at a time and never sits in memory whole
//! as anything larger than its own bytes.
//! <https://opentelemetry.io/docs/specs/otlp/>

mod json;
mod points;
mod proto;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Document, Tally};

/// Gives `sink` a document for each data point of `request`, an `ExportMetricsServiceRequest` in protobuf. A point
/// without a time gets `now`, in nanoseconds after 1970. The tally says which points cannot be stored.
///
/// # Errors
///
/// When the request cannot be read, and those of `sink`.
pub fn from_protobuf<E: From<String>>(
    request: &[u8],
    now: u64,
    sink: &mut dyn FnMut(&Document<'_>) -> Result<(), E>,
) -> Result<Tally, E> {
    points::documents(&proto::Proto(request), now, sink)
}

/// [`from_protobuf`] for a request in protobuf's JSON.
///
/// # Errors
///
/// Those of [`from_protobuf`].
pub fn from_json<E: From<String>>(
    request: &[u8],
    now: u64,
    sink: &mut dyn FnMut(&Document<'_>) -> Result<(), E>,
) -> Result<Tally, E> {
    points::documents(&json::Json::new(request)?, now, sink)
}

/// A message that has not been read yet.
pub(crate) trait Encoded: Sized {
    fn resource_metrics(&self) -> Result<Vec<Self>, String>;
    fn resource(&self) -> Result<ResourceMetrics<Self>, String>;
    fn scope(&self) -> Result<ScopeMetrics<Self>, String>;
    fn metric(&self) -> Result<Metric<Self>, String>;
    fn number(&self) -> Result<Number, String>;
    fn histogram(&self) -> Result<Histogram, String>;
    fn exponential(&self) -> Result<Exponential, String>;
    fn summary(&self) -> Result<Summary, String>;
}

#[derive(Debug)]
pub(crate) struct ResourceMetrics<P> {
    pub(crate) resource: Resource,
    pub(crate) scope_metrics: Vec<P>,
    pub(crate) schema_url: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Resource {
    pub(crate) attributes: Attributes,
    pub(crate) dropped_attributes_count: u32,
}

#[derive(Debug)]
pub(crate) struct ScopeMetrics<P> {
    pub(crate) scope: Scope,
    pub(crate) metrics: Vec<P>,
    pub(crate) schema_url: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Scope {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) attributes: Attributes,
    pub(crate) dropped_attributes_count: u32,
}

#[derive(Debug)]
pub(crate) struct Metric<P> {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) unit: String,
    pub(crate) metadata: Attributes,
    /// None for a kind of metric this release does not know.
    pub(crate) data: Option<Data<P>>,
}

#[derive(Debug)]
pub(crate) enum Data<P> {
    Gauge(Points<P>),
    Sum(Points<P>),
    Histogram(Points<P>),
    ExponentialHistogram(Points<P>),
    Summary(Points<P>),
}

/// The data points of a metric, and what a sum or a histogram says of all of them.
#[derive(Debug)]
pub(crate) struct Points<P> {
    pub(crate) each: Vec<P>,
    pub(crate) aggregation_temporality: u32,
    pub(crate) is_monotonic: bool,
}

/// What every kind of data point has.
#[derive(Debug, Default)]
pub(crate) struct Point {
    pub(crate) attributes: Attributes,
    pub(crate) start_time_unix_nano: u64,
    pub(crate) time_unix_nano: u64,
    pub(crate) flags: u32,
}

/// A data point of a gauge or a sum.
#[derive(Debug, Default)]
pub(crate) struct Number {
    pub(crate) point: Point,
    pub(crate) value: Option<f64>,
    pub(crate) exemplars: Vec<Exemplar>,
}

#[derive(Debug, Default)]
pub(crate) struct Histogram {
    pub(crate) point: Point,
    pub(crate) count: u64,
    pub(crate) sum: Option<f64>,
    pub(crate) min: Option<f64>,
    pub(crate) max: Option<f64>,
    pub(crate) bucket_counts: Vec<u64>,
    pub(crate) explicit_bounds: Vec<f64>,
    pub(crate) exemplars: Vec<Exemplar>,
}

#[derive(Debug, Default)]
pub(crate) struct Exponential {
    pub(crate) point: Point,
    pub(crate) count: u64,
    pub(crate) sum: Option<f64>,
    pub(crate) min: Option<f64>,
    pub(crate) max: Option<f64>,
    pub(crate) scale: i32,
    pub(crate) zero_count: u64,
    pub(crate) zero_threshold: f64,
    pub(crate) positive: Buckets,
    pub(crate) negative: Buckets,
    pub(crate) exemplars: Vec<Exemplar>,
}

/// The buckets of one sign: `counts[0]` is the bucket with the index `offset`.
#[derive(Debug, Default)]
pub(crate) struct Buckets {
    pub(crate) offset: i32,
    pub(crate) counts: Vec<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct Summary {
    pub(crate) point: Point,
    pub(crate) count: u64,
    pub(crate) sum: f64,
    /// Each quantile and its value.
    pub(crate) quantiles: Vec<(f64, f64)>,
}

#[derive(Debug, Default)]
pub(crate) struct Exemplar {
    pub(crate) time_unix_nano: u64,
    pub(crate) value: Option<f64>,
    /// In lowercase hexadecimal, empty when there is none.
    pub(crate) span_id: String,
    pub(crate) trace_id: String,
    pub(crate) attributes: Attributes,
}

/// Attributes by name. Of two with one name the last counts.
#[derive(Debug, Default)]
pub(crate) struct Attributes(pub(crate) Map<String, Value>);
