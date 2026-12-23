//! The documents of an OTLP request, one for each data point.

use serde_json::{Map, Value, json};

pub(super) use edgewit_core::aggs::values::to_f64;

use super::{Attributes, Data, Encoded, Exemplar, Point, Resource, Scope};
use crate::{
    Tally,
    document::{
        self, Bucket, Document, Measured, Quantile, Totals, explicit_buckets, exponential_buckets,
        instant,
    },
};

/// The flag of a data point that says its source had nothing to report. It holds no measurement.
const NO_RECORDED_VALUE: u32 = 1;

const NOT_A_NUMBER: &str = "a data point has no finite value";

/// Gives `sink` a document for each data point of `request`. A point without a time gets `now`. The tally says which
/// points cannot be stored.
///
/// # Errors
///
/// When the request cannot be read, and those of `sink`.
pub(super) fn documents<E: From<String>>(
    request: &impl Encoded,
    now: u64,
    sink: &mut dyn FnMut(&Document<'_>) -> Result<(), E>,
) -> Result<Tally, E> {
    let mut tally = Tally::default();
    for resource in request.resource_metrics()? {
        let resource = resource.resource()?;
        let service = resource.resource.attributes.0.get("service.name").cloned();
        let shown = shown_resource(resource.resource, &resource.schema_url);
        for scope in resource.scope_metrics {
            let scope = scope.scope()?;
            let shown_scope = shown_scope(scope.scope);
            for metric in scope.metrics {
                let metric = metric.metric()?;
                let common = Document {
                    name: &metric.name,
                    description: &metric.description,
                    unit: &metric.unit,
                    service_name: service.as_ref().and_then(Value::as_str),
                    resource: shown.as_ref(),
                    instrumentation_scope: shown_scope.as_ref(),
                    schema_url: &scope.schema_url,
                    metadata: some(&metric.metadata),
                    ..Document::default()
                };
                let mut all = Points {
                    common,
                    now,
                    tally: &mut tally,
                    sink,
                };
                match metric.data {
                    Some(data) => all.of(&data)?,
                    None => all.tally.reject("a metric has no data this release knows"),
                }
            }
        }
    }
    Ok(tally)
}

/// The data points of one metric.
struct Points<'a, E> {
    /// What the documents of all of them have.
    common: Document<'a>,
    now: u64,
    tally: &'a mut Tally,
    sink: &'a mut dyn FnMut(&Document<'_>) -> Result<(), E>,
}

impl<E: From<String>> Points<'_, E> {
    fn of(&mut self, data: &Data<impl Encoded>) -> Result<(), E> {
        match data {
            Data::Gauge(points) => self.numbers(&points.each, |value| Measured::Gauge { value }),
            Data::Sum(points) => self.numbers(&points.each, |value| Measured::Sum {
                value,
                is_monotonic: points.is_monotonic,
                aggregation_temporality: temporality(points.aggregation_temporality),
            }),
            Data::Histogram(points) => {
                self.histograms(&points.each, temporality(points.aggregation_temporality))
            }
            Data::ExponentialHistogram(points) => {
                self.exponentials(&points.each, temporality(points.aggregation_temporality))
            }
            Data::Summary(points) => self.summaries(&points.each),
        }
    }

    fn numbers(
        &mut self,
        points: &[impl Encoded],
        measured: impl Fn(f64) -> Measured,
    ) -> Result<(), E> {
        for point in points {
            let read = point.number()?;
            let value = read.value.and_then(finite).map(&measured);
            self.add(&read.point, &read.exemplars, value.ok_or(NOT_A_NUMBER))?;
        }
        Ok(())
    }

    fn histograms(
        &mut self,
        points: &[impl Encoded],
        aggregation_temporality: &'static str,
    ) -> Result<(), E> {
        for point in points {
            let read = point.histogram()?;
            let (counts, bounds) = (read.bucket_counts, read.explicit_bounds);
            let fits = counts.is_empty() && bounds.is_empty() || counts.len() == bounds.len() + 1;
            let measured = if !fits {
                Err("a histogram does not have one bucket more than it has bounds")
            } else if bounds.iter().any(|bound| !bound.is_finite()) {
                Err("a histogram has a bound that is no finite number")
            } else {
                Ok(Measured::Histogram {
                    totals: totals(read.count, read.sum, read.min, read.max),
                    aggregation_temporality,
                    bucket_counts: counts.len(),
                    explicit_bounds_count: bounds.len(),
                    buckets: explicit_buckets(&counts, &bounds),
                    bucket_counts_list: counts,
                    explicit_bounds: bounds,
                })
            };
            self.add(&read.point, &read.exemplars, measured)?;
        }
        Ok(())
    }

    fn exponentials(
        &mut self,
        points: &[impl Encoded],
        aggregation_temporality: &'static str,
    ) -> Result<(), E> {
        for point in points {
            let read = point.exponential()?;
            let (positive, negative) = (read.positive, read.negative);
            let mirrored = exponential_buckets(read.scale, negative.offset, &negative.counts)
                .into_iter()
                .map(|bucket| Bucket {
                    min: -bucket.max,
                    max: -bucket.min,
                    count: bucket.count,
                });
            let measured = Measured::ExponentialHistogram {
                totals: totals(read.count, read.sum, read.min, read.max),
                aggregation_temporality,
                scale: read.scale,
                zero_count: read.zero_count,
                zero_threshold: finite(read.zero_threshold).unwrap_or_default(),
                positive_offset: positive.offset,
                positive_buckets: exponential_buckets(
                    read.scale,
                    positive.offset,
                    &positive.counts,
                ),
                positive: positive.counts,
                negative_offset: negative.offset,
                negative_buckets: mirrored.collect(),
                negative: negative.counts,
            };
            self.add(&read.point, &read.exemplars, Ok(measured))?;
        }
        Ok(())
    }

    fn summaries(&mut self, points: &[impl Encoded]) -> Result<(), E> {
        for point in points {
            let read = point.summary()?;
            // A summary that measured nothing lately has quantiles that are not a number.
            let quantiles: Vec<Quantile> = read
                .quantiles
                .into_iter()
                .filter(|(quantile, value)| quantile.is_finite() && value.is_finite())
                .map(|(quantile, value)| Quantile { quantile, value })
                .collect();
            let measured = Measured::Summary {
                totals: totals(read.count, Some(read.sum), None, None),
                quantile_values_count: quantiles.len(),
                quantiles,
            };
            self.add(&read.point, &[], Ok(measured))?;
        }
        Ok(())
    }

    /// Gives the sink the document of `point`, or counts why there is none.
    fn add(
        &mut self,
        point: &Point,
        exemplars: &[Exemplar],
        measured: Result<Measured, &'static str>,
    ) -> Result<(), E> {
        if point.flags & NO_RECORDED_VALUE != 0 {
            return Ok(());
        }
        let measured = match measured {
            Ok(measured) => measured,
            Err(why) => {
                self.tally.reject(why);
                return Ok(());
            }
        };
        let nanos = match point.time_unix_nano {
            0 => self.now,
            nanos => nanos,
        };
        let Some(time) = instant(nanos) else {
            self.tally
                .reject("a data point is from after the year 2262");
            return Ok(());
        };
        (self.sink)(&Document {
            timestamp: &time,
            time: &time,
            start_time: set(point.start_time_unix_nano),
            attributes: some(&point.attributes),
            flags: Some(point.flags).filter(|&flags| flags != 0),
            exemplars: exemplars.iter().map(shown_exemplar).collect(),
            measured,
            ..self.common.clone()
        })
    }
}

/// A time that may be left out, which is 0 then.
fn set(nanos: u64) -> Option<String> {
    (nanos != 0).then(|| instant(nanos)).flatten()
}

fn some(attributes: &Attributes) -> Option<&Map<String, Value>> {
    Some(&attributes.0).filter(|attributes| !attributes.is_empty())
}

fn finite(value: f64) -> Option<f64> {
    Some(value).filter(|value| value.is_finite())
}

fn totals(count: u64, sum: Option<f64>, min: Option<f64>, max: Option<f64>) -> Totals {
    Totals {
        count,
        sum: sum.and_then(finite),
        min: min.and_then(finite),
        max: max.and_then(finite),
    }
}

/// The name of an `AggregationTemporality`.
fn temporality(number: u32) -> &'static str {
    match number {
        1 => "AGGREGATION_TEMPORALITY_DELTA",
        2 => "AGGREGATION_TEMPORALITY_CUMULATIVE",
        _ => "AGGREGATION_TEMPORALITY_UNSPECIFIED",
    }
}

fn shown_exemplar(exemplar: &Exemplar) -> document::Exemplar<'_> {
    document::Exemplar {
        time: set(exemplar.time_unix_nano),
        value: exemplar.value.and_then(finite),
        span_id: &exemplar.span_id,
        trace_id: &exemplar.trace_id,
        attributes: some(&exemplar.attributes),
    }
}

fn shown_resource(resource: Resource, schema_url: &str) -> Option<Value> {
    object([
        ("attributes", resource.attributes.0.into()),
        (
            "droppedAttributesCount",
            resource.dropped_attributes_count.into(),
        ),
        ("schemaUrl", schema_url.into()),
    ])
}

fn shown_scope(scope: Scope) -> Option<Value> {
    object([
        ("name", scope.name.into()),
        ("version", scope.version.into()),
        ("attributes", scope.attributes.0.into()),
        (
            "droppedAttributesCount",
            scope.dropped_attributes_count.into(),
        ),
    ])
}

/// An object of the `fields` that say something, if any does.
fn object<const N: usize>(fields: [(&str, Value); N]) -> Option<Value> {
    let said = fields
        .into_iter()
        .filter(|(_, value)| ![json!(""), json!(0), json!({})].contains(value))
        .map(|(name, value)| (name.to_owned(), value));
    let said: Map<String, Value> = said.collect();
    (!said.is_empty()).then(|| said.into())
}
