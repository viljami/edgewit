//! OTLP in JSON: protobuf's JSON mapping, with trace and span ids in hexadecimal and enums as numbers.
//! <https://opentelemetry.io/docs/specs/otlp/#json-protobuf-encoding>

use std::{fmt, str::FromStr};

use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error as _, SeqAccess, Visitor},
};
use serde_json::{Map, Value, value::RawValue};

use super::{
    Attributes, Buckets, Data, Encoded, Exemplar, Exponential, Histogram, Metric, Number, Point,
    Points, ResourceMetrics, ScopeMetrics, Summary, points::to_f64,
};

use crate::limits::{self, POINT};

/// A JSON object that has not been read yet.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(transparent)]
pub(super) struct Json<'a>(#[serde(borrow)] &'a RawValue);

/// A list of messages that have not been read yet.
#[derive(Debug, Default)]
struct List<'a>(Vec<Json<'a>>);

impl<'de: 'a, 'a> Deserialize<'de> for List<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(Listed)
    }
}

struct Listed;

impl<'de> Visitor<'de> for Listed {
    type Value = List<'de>;

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("a list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut messages = Vec::new();
        while let Some(message) = seq.next_element()? {
            messages.push(message);
            limits::list(messages.len()).map_err(A::Error::custom)?;
        }
        Ok(List(messages))
    }
}

/// A number, or the text protobuf writes it as: a 64-bit integer, `NaN` or `Infinity`.
#[derive(Debug, Default, Clone, Copy)]
struct Lenient<T>(T);

impl<'de, T: FromStr + Default> Deserialize<'de> for Lenient<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = match Value::deserialize(deserializer)? {
            Value::Null => return Ok(Self::default()),
            Value::String(text) => text,
            Value::Number(number) => number.to_string(),
            other => return Err(D::Error::custom(format!("[{other}] is not a number"))),
        };
        text.parse()
            .map(Self)
            .map_err(|_| D::Error::custom(format!("[{text}] is not a number of its type")))
    }
}

fn plain<T>(numbers: Vec<Lenient<T>>) -> Vec<T> {
    numbers.into_iter().map(|Lenient(number)| number).collect()
}

/// `aggregationTemporality`, a number; its name is let through as other receivers do.
#[derive(Debug, Default)]
struct Temporality(u32);

impl<'de> Deserialize<'de> for Temporality {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let json = <&RawValue>::deserialize(deserializer)?;
        let value: Value = Json(json)
            .small("aggregationTemporality")
            .map_err(D::Error::custom)?;
        Ok(Self(match value.as_str() {
            Some("AGGREGATION_TEMPORALITY_DELTA") => 1,
            Some("AGGREGATION_TEMPORALITY_CUMULATIVE") => 2,
            _ => value
                .as_u64()
                .and_then(|number| u32::try_from(number).ok())
                .unwrap_or_default(),
        }))
    }
}

/// A value of any type, in the field of its type.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AnyValue {
    #[serde(rename = "stringValue")]
    text: Option<String>,
    #[serde(rename = "boolValue")]
    truth: Option<bool>,
    #[serde(rename = "intValue")]
    integer: Option<Lenient<i64>>,
    #[serde(rename = "doubleValue")]
    double: Option<Lenient<f64>>,
    #[serde(rename = "arrayValue")]
    list: Option<ArrayValue>,
    #[serde(rename = "kvlistValue")]
    map: Option<KeyValueList>,
    /// Base64, which is what a document keeps bytes as.
    #[serde(rename = "bytesValue")]
    bytes: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ArrayValue {
    values: Vec<AnyValue>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct KeyValueList {
    values: Attributes,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct KeyValue {
    key: String,
    value: AnyValue,
}

impl From<AnyValue> for Value {
    fn from(any: AnyValue) -> Self {
        any.text
            .or(any.bytes)
            .map(Self::from)
            .or(any.truth.map(Self::from))
            .or(any.integer.map(|Lenient(value)| value.into()))
            .or(any.double.map(|Lenient(value)| value.into()))
            .or(any
                .list
                .map(|array| array.values.into_iter().map(Self::from).collect()))
            .or(any.map.map(|list| list.values.0.into()))
            .unwrap_or_default()
    }
}

impl<'de> Deserialize<'de> for Attributes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let pairs = Vec::<KeyValue>::deserialize(deserializer)?;
        let pairs = pairs.into_iter().map(|pair| (pair.key, pair.value.into()));
        Ok(Self(pairs.collect::<Map<_, _>>()))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    #[serde(borrow, default)]
    resource_metrics: List<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsonResourceMetrics<'a> {
    #[serde(borrow)]
    resource: Option<Json<'a>>,
    #[serde(borrow, default)]
    scope_metrics: List<'a>,
    #[serde(default)]
    schema_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsonScopeMetrics<'a> {
    #[serde(borrow)]
    scope: Option<Json<'a>>,
    #[serde(borrow, default)]
    metrics: List<'a>,
    #[serde(default)]
    schema_url: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct JsonMetric<'a> {
    name: String,
    description: String,
    unit: String,
    #[serde(borrow)]
    metadata: Option<Json<'a>>,
    #[serde(borrow)]
    gauge: Option<JsonPoints<'a>>,
    #[serde(borrow)]
    sum: Option<JsonPoints<'a>>,
    #[serde(borrow)]
    histogram: Option<JsonPoints<'a>>,
    #[serde(borrow)]
    exponential_histogram: Option<JsonPoints<'a>>,
    #[serde(borrow)]
    summary: Option<JsonPoints<'a>>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct JsonPoints<'a> {
    #[serde(borrow)]
    data_points: List<'a>,
    aggregation_temporality: Temporality,
    is_monotonic: bool,
}

/// A data point of any kind: a field means the same in each kind that has it.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct JsonPoint {
    attributes: Attributes,
    start_time_unix_nano: Lenient<u64>,
    time_unix_nano: Lenient<u64>,
    flags: u32,
    as_double: Option<Lenient<f64>>,
    as_int: Option<Lenient<i64>>,
    count: Lenient<u64>,
    sum: Option<Lenient<f64>>,
    min: Option<Lenient<f64>>,
    max: Option<Lenient<f64>>,
    bucket_counts: Vec<Lenient<u64>>,
    explicit_bounds: Vec<Lenient<f64>>,
    scale: i32,
    zero_count: Lenient<u64>,
    zero_threshold: Lenient<f64>,
    positive: JsonBuckets,
    negative: JsonBuckets,
    quantile_values: Vec<Quantile>,
    exemplars: Vec<JsonExemplar>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct JsonBuckets {
    offset: i32,
    bucket_counts: Vec<Lenient<u64>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Quantile {
    quantile: Lenient<f64>,
    value: Lenient<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct JsonExemplar {
    time_unix_nano: Lenient<u64>,
    as_double: Option<Lenient<f64>>,
    as_int: Option<Lenient<i64>>,
    span_id: String,
    trace_id: String,
    filtered_attributes: Attributes,
}

/// The value of a point or an exemplar, which has one of the two.
fn value(double: Option<Lenient<f64>>, integer: Option<Lenient<i64>>) -> Option<f64> {
    double
        .map(|Lenient(value)| value)
        .or(integer.map(|Lenient(value)| to_f64(value)))
}

impl From<JsonBuckets> for Buckets {
    fn from(buckets: JsonBuckets) -> Self {
        Self {
            offset: buckets.offset,
            counts: plain(buckets.bucket_counts),
        }
    }
}

impl From<JsonExemplar> for Exemplar {
    fn from(exemplar: JsonExemplar) -> Self {
        Self {
            time_unix_nano: exemplar.time_unix_nano.0,
            value: value(exemplar.as_double, exemplar.as_int),
            span_id: exemplar.span_id.to_ascii_lowercase(),
            trace_id: exemplar.trace_id.to_ascii_lowercase(),
            attributes: exemplar.filtered_attributes,
        }
    }
}

impl JsonPoint {
    /// What every kind has, and the exemplars.
    fn common(&mut self) -> (Point, Vec<Exemplar>) {
        let point = Point {
            attributes: std::mem::take(&mut self.attributes),
            start_time_unix_nano: self.start_time_unix_nano.0,
            time_unix_nano: self.time_unix_nano.0,
            flags: self.flags,
        };
        let exemplars = std::mem::take(&mut self.exemplars);
        (point, exemplars.into_iter().map(Exemplar::from).collect())
    }
}

impl<'a> Json<'a> {
    /// The request `body`.
    pub(super) fn new(body: &'a [u8]) -> Result<Self, String> {
        serde_json::from_slice(body)
            .map(Self)
            .map_err(|err| format!("the body is not JSON: {err}"))
    }

    /// Reads a message that takes much more memory once it is read, `what` it is.
    fn small<T: Deserialize<'a>>(self, what: &str) -> Result<T, String> {
        limits::message(what, self.0.get().len())?;
        self.read()
    }

    fn read<T: Deserialize<'a>>(self) -> Result<T, String> {
        serde_json::from_str(self.0.get())
            .map_err(|err| format!("the body is not OTLP metrics in JSON: {err}"))
    }
}

/// A message that may be left out.
trait Small {
    fn small<T: DeserializeOwned + Default>(self, what: &str) -> Result<T, String>;
}

impl Small for Option<Json<'_>> {
    fn small<T: DeserializeOwned + Default>(self, what: &str) -> Result<T, String> {
        self.map_or_else(|| Ok(T::default()), |json| json.small(what))
    }
}

impl<'a> Encoded for Json<'a> {
    fn resource_metrics(&self) -> Result<Vec<Self>, String> {
        Ok(self.read::<Request<'a>>()?.resource_metrics.0)
    }

    fn resource(&self) -> Result<ResourceMetrics<Self>, String> {
        let read: JsonResourceMetrics<'a> = self.read()?;
        Ok(ResourceMetrics {
            resource: read.resource.small("a resource")?,
            scope_metrics: read.scope_metrics.0,
            schema_url: read.schema_url,
        })
    }

    fn scope(&self) -> Result<ScopeMetrics<Self>, String> {
        let read: JsonScopeMetrics<'a> = self.read()?;
        Ok(ScopeMetrics {
            scope: read.scope.small("a scope")?,
            metrics: read.metrics.0,
            schema_url: read.schema_url,
        })
    }

    fn metric(&self) -> Result<Metric<Self>, String> {
        let read: JsonMetric<'a> = self.read()?;
        let points = |points: JsonPoints<'a>| Points {
            each: points.data_points.0,
            aggregation_temporality: points.aggregation_temporality.0,
            is_monotonic: points.is_monotonic,
        };
        let data = (read.gauge.map(|it| Data::Gauge(points(it))))
            .or(read.sum.map(|it| Data::Sum(points(it))))
            .or(read.histogram.map(|it| Data::Histogram(points(it))))
            .or((read.exponential_histogram).map(|it| Data::ExponentialHistogram(points(it))))
            .or(read.summary.map(|it| Data::Summary(points(it))));
        Ok(Metric {
            name: read.name,
            description: read.description,
            unit: read.unit,
            metadata: read.metadata.small("a metric")?,
            data,
        })
    }

    fn number(&self) -> Result<Number, String> {
        let mut read: JsonPoint = self.small(POINT)?;
        let (point, exemplars) = read.common();
        Ok(Number {
            point,
            value: value(read.as_double, read.as_int),
            exemplars,
        })
    }

    fn histogram(&self) -> Result<Histogram, String> {
        let mut read: JsonPoint = self.small(POINT)?;
        let (point, exemplars) = read.common();
        Ok(Histogram {
            point,
            count: read.count.0,
            sum: read.sum.map(|sum| sum.0),
            min: read.min.map(|min| min.0),
            max: read.max.map(|max| max.0),
            bucket_counts: plain(read.bucket_counts),
            explicit_bounds: plain(read.explicit_bounds),
            exemplars,
        })
    }

    fn exponential(&self) -> Result<Exponential, String> {
        let mut read: JsonPoint = self.small(POINT)?;
        let (point, exemplars) = read.common();
        Ok(Exponential {
            point,
            count: read.count.0,
            sum: read.sum.map(|sum| sum.0),
            min: read.min.map(|min| min.0),
            max: read.max.map(|max| max.0),
            scale: read.scale,
            zero_count: read.zero_count.0,
            zero_threshold: read.zero_threshold.0,
            positive: read.positive.into(),
            negative: read.negative.into(),
            exemplars,
        })
    }

    fn summary(&self) -> Result<Summary, String> {
        let mut read: JsonPoint = self.small(POINT)?;
        let (point, _) = read.common();
        let quantiles = read.quantile_values.into_iter();
        Ok(Summary {
            point,
            count: read.count.0,
            sum: read.sum.unwrap_or_default().0,
            quantiles: quantiles.map(|q| (q.quantile.0, q.value.0)).collect(),
        })
    }
}
