//! OTLP in protobuf's binary format. The field numbers are those of `opentelemetry/proto/metrics/v1/metrics.proto`.
//! <https://github.com/open-telemetry/opentelemetry-proto>

use std::fmt::Write;

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::Value as JsonValue;

use super::{
    Buckets, Data, Encoded, Exemplar, Exponential, Histogram, Metric, Number, Point, Points,
    ResourceMetrics, ScopeMetrics, Summary, points::to_f64,
};
use crate::limits::{self, POINT};
use crate::wire::{Fields, Malformed, Value, check};

/// The fields of a `Metric` that hold data points, one for each kind.
const DATA: [u64; 5] = [5, 7, 9, 10, 11];

/// How deep an attribute's lists may nest: protobuf readers stop at 100 messages, two for each list.
const MAX_DEPTH: u32 = 50;

/// A message that has not been read yet.
#[derive(Debug, Clone, Copy)]
pub(super) struct Proto<'a>(pub(super) &'a [u8]);

impl<'a> Proto<'a> {
    /// Calls `take` with each field.
    fn each(
        self,
        mut take: impl FnMut(u64, Value<'a>) -> Result<(), Malformed>,
    ) -> Result<(), Malformed> {
        Fields::new(self.0).try_for_each(|field| {
            let (number, value) = field?;
            take(number, value)
        })
    }
}

fn read<T>(result: Result<T, Malformed>) -> Result<T, String> {
    result.map_err(|Malformed| "the body is not OTLP metrics in protobuf".to_owned())
}

/// The name and the value of a `KeyValue`, added to `into`.
fn attribute(
    pair: Value<'_>,
    into: &mut serde_json::Map<String, JsonValue>,
    depth: u32,
) -> Result<(), Malformed> {
    let (mut key, mut value) = (String::new(), JsonValue::Null);
    Proto(pair.bytes()?).each(|number, field| {
        match number {
            1 => key = field.text()?,
            2 => value = any_value(field.bytes()?, depth)?,
            _ => {}
        }
        Ok(())
    })?;
    into.insert(key, value);
    Ok(())
}

fn any_value(message: &[u8], depth: u32) -> Result<JsonValue, Malformed> {
    if depth == MAX_DEPTH {
        return Err(Malformed);
    }
    let mut value = JsonValue::Null;
    Proto(message).each(|number, field| {
        value = match number {
            1 => field.text()?.into(),
            2 => (field.varint()? != 0).into(),
            3 => field.varint()?.cast_signed().into(),
            4 => field.double()?.into(),
            5 => {
                let mut values = Vec::new();
                Proto(field.bytes()?).each(|number, item| {
                    if number == 1 {
                        values.push(any_value(item.bytes()?, depth + 1)?);
                    }
                    Ok(())
                })?;
                values.into()
            }
            6 => {
                let mut values = serde_json::Map::new();
                Proto(field.bytes()?).each(|number, pair| {
                    if number == 1 {
                        attribute(pair, &mut values, depth + 1)?;
                    }
                    Ok(())
                })?;
                values.into()
            }
            7 => BASE64_STANDARD.encode(field.bytes()?).into(),
            _ => return Ok(()),
        };
        Ok(())
    })?;
    Ok(value)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// An `sfixed64` as the number a document holds.
fn integer(value: Value<'_>) -> Result<f64, Malformed> {
    Ok(to_f64(value.fixed64()?.cast_signed()))
}

fn exemplar(message: &[u8]) -> Result<Exemplar, Malformed> {
    let mut read = Exemplar::default();
    Proto(message).each(|number, field| {
        match number {
            2 => read.time_unix_nano = field.fixed64()?,
            3 => read.value = Some(field.double()?),
            4 => read.span_id = hex(field.bytes()?),
            5 => read.trace_id = hex(field.bytes()?),
            6 => read.value = Some(integer(field)?),
            7 => attribute(field, &mut read.attributes.0, 0)?,
            _ => {}
        }
        Ok(())
    })?;
    Ok(read)
}

fn buckets(message: &[u8]) -> Result<Buckets, Malformed> {
    let mut read = Buckets::default();
    Proto(message).each(|number, field| match number {
        1 => {
            read.offset = field.sint32()?;
            Ok(())
        }
        2 => field.varints(&mut read.counts),
        _ => Ok(()),
    })?;
    Ok(read)
}

fn points(message: &[u8]) -> Result<Points<Proto<'_>>, Malformed> {
    let mut read = Points {
        each: Vec::new(),
        aggregation_temporality: 0,
        is_monotonic: false,
    };
    Proto(message).each(|number, field| {
        match number {
            1 => read.each.push(Proto(field.bytes()?)),
            2 => read.aggregation_temporality = field.uint32()?,
            3 => read.is_monotonic = field.varint()? != 0,
            _ => {}
        }
        Ok(())
    })?;
    Ok(read)
}

/// The start and the time of a point, which have the same numbers in every kind.
fn times(point: &mut Point, number: u64, field: Value<'_>) -> Result<(), Malformed> {
    match number {
        2 => point.start_time_unix_nano = field.fixed64()?,
        3 => point.time_unix_nano = field.fixed64()?,
        _ => {}
    }
    Ok(())
}

impl Encoded for Proto<'_> {
    fn resource_metrics(&self) -> Result<Vec<Self>, String> {
        check(self.0, "the request", &[1])?;
        let mut read_here = Vec::new();
        read(self.each(|number, field| {
            if number == 1 {
                read_here.push(Self(field.bytes()?));
            }
            Ok(())
        }))?;
        Ok(read_here)
    }

    fn resource(&self) -> Result<ResourceMetrics<Self>, String> {
        check(self.0, "a resource", &[2])?;
        let mut found = ResourceMetrics {
            resource: super::Resource::default(),
            scope_metrics: Vec::new(),
            schema_url: String::new(),
        };
        read(self.each(|number, field| {
            match number {
                1 => Proto(field.bytes()?).each(|number, field| {
                    match number {
                        1 => attribute(field, &mut found.resource.attributes.0, 0)?,
                        2 => found.resource.dropped_attributes_count = field.uint32()?,
                        _ => {}
                    }
                    Ok(())
                })?,
                2 => found.scope_metrics.push(Self(field.bytes()?)),
                3 => found.schema_url = field.text()?,
                _ => {}
            }
            Ok(())
        }))?;
        Ok(found)
    }

    fn scope(&self) -> Result<ScopeMetrics<Self>, String> {
        check(self.0, "a scope", &[2])?;
        let mut found = ScopeMetrics {
            scope: super::Scope::default(),
            metrics: Vec::new(),
            schema_url: String::new(),
        };
        read(self.each(|number, field| {
            match number {
                1 => Proto(field.bytes()?).each(|number, field| {
                    match number {
                        1 => found.scope.name = field.text()?,
                        2 => found.scope.version = field.text()?,
                        3 => attribute(field, &mut found.scope.attributes.0, 0)?,
                        4 => found.scope.dropped_attributes_count = field.uint32()?,
                        _ => {}
                    }
                    Ok(())
                })?,
                2 => found.metrics.push(Self(field.bytes()?)),
                3 => found.schema_url = field.text()?,
                _ => {}
            }
            Ok(())
        }))?;
        Ok(found)
    }

    fn metric(&self) -> Result<Metric<Self>, String> {
        check(self.0, "a metric", &DATA)?;
        for (number, data) in Fields::new(self.0).map_while(Result::ok) {
            if let (true, Ok(data)) = (DATA.contains(&number), data.bytes()) {
                check(data, "a metric", &[1])?;
            }
        }
        let mut found = Metric {
            name: String::new(),
            description: String::new(),
            unit: String::new(),
            metadata: super::Attributes::default(),
            data: None,
        };
        read(self.each(|number, field| {
            match number {
                1 => found.name = field.text()?,
                2 => found.description = field.text()?,
                3 => found.unit = field.text()?,
                5 => found.data = Some(Data::Gauge(points(field.bytes()?)?)),
                7 => found.data = Some(Data::Sum(points(field.bytes()?)?)),
                9 => found.data = Some(Data::Histogram(points(field.bytes()?)?)),
                10 => found.data = Some(Data::ExponentialHistogram(points(field.bytes()?)?)),
                11 => found.data = Some(Data::Summary(points(field.bytes()?)?)),
                12 => attribute(field, &mut found.metadata.0, 0)?,
                _ => {}
            }
            Ok(())
        }))?;
        Ok(found)
    }

    fn number(&self) -> Result<Number, String> {
        limits::message(POINT, self.0.len())?;
        let mut found = Number::default();
        read(self.each(|number, field| {
            match number {
                4 => found.value = Some(field.double()?),
                5 => found.exemplars.push(exemplar(field.bytes()?)?),
                6 => found.value = Some(integer(field)?),
                7 => attribute(field, &mut found.point.attributes.0, 0)?,
                8 => found.point.flags = field.uint32()?,
                _ => times(&mut found.point, number, field)?,
            }
            Ok(())
        }))?;
        Ok(found)
    }

    fn histogram(&self) -> Result<Histogram, String> {
        limits::message(POINT, self.0.len())?;
        let mut found = Histogram::default();
        let mut bounds = Vec::new();
        read(self.each(|number, field| {
            match number {
                4 => found.count = field.fixed64()?,
                5 => found.sum = Some(field.double()?),
                6 => field.fixed64s(&mut found.bucket_counts)?,
                7 => field.fixed64s(&mut bounds)?,
                8 => found.exemplars.push(exemplar(field.bytes()?)?),
                9 => attribute(field, &mut found.point.attributes.0, 0)?,
                10 => found.point.flags = field.uint32()?,
                11 => found.min = Some(field.double()?),
                12 => found.max = Some(field.double()?),
                _ => times(&mut found.point, number, field)?,
            }
            Ok(())
        }))?;
        found.explicit_bounds = bounds.into_iter().map(f64::from_bits).collect();
        Ok(found)
    }

    fn exponential(&self) -> Result<Exponential, String> {
        limits::message(POINT, self.0.len())?;
        let mut found = Exponential::default();
        read(self.each(|number, field| {
            match number {
                1 => attribute(field, &mut found.point.attributes.0, 0)?,
                4 => found.count = field.fixed64()?,
                5 => found.sum = Some(field.double()?),
                6 => found.scale = field.sint32()?,
                7 => found.zero_count = field.fixed64()?,
                8 => found.positive = buckets(field.bytes()?)?,
                9 => found.negative = buckets(field.bytes()?)?,
                10 => found.point.flags = field.uint32()?,
                11 => found.exemplars.push(exemplar(field.bytes()?)?),
                12 => found.min = Some(field.double()?),
                13 => found.max = Some(field.double()?),
                14 => found.zero_threshold = field.double()?,
                _ => times(&mut found.point, number, field)?,
            }
            Ok(())
        }))?;
        Ok(found)
    }

    fn summary(&self) -> Result<Summary, String> {
        limits::message(POINT, self.0.len())?;
        let mut found = Summary::default();
        read(self.each(|number, field| {
            match number {
                4 => found.count = field.fixed64()?,
                5 => found.sum = field.double()?,
                6 => {
                    let mut pair = (0.0, 0.0);
                    Proto(field.bytes()?).each(|number, field| {
                        match number {
                            1 => pair.0 = field.double()?,
                            2 => pair.1 = field.double()?,
                            _ => {}
                        }
                        Ok(())
                    })?;
                    found.quantiles.push(pair);
                }
                7 => attribute(field, &mut found.point.attributes.0, 0)?,
                8 => found.point.flags = field.uint32()?,
                _ => times(&mut found.point, number, field)?,
            }
            Ok(())
        }))?;
        Ok(found)
    }
}
