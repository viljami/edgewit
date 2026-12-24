//! What a Prometheus sends by remote write 1.0, uncompressed: a `prometheus.WriteRequest`, whose series each have labels
//! and samples.
//! <https://prometheus.io/docs/specs/prw/remote_write_spec/>
//!
//! A sample becomes one document. The parts of a histogram (`_bucket`, `_sum` and `_count`) are not put together,
//! because a Prometheus spreads the series of one over its requests.

use serde_json::{Map, Value as Json};

use crate::{
    Document, Tally,
    document::{CUMULATIVE, Measured, instant},
    wire::{Fields, Malformed, Value, check},
};

/// The label that holds a series' name.
const NAME: &str = "__name__";

/// The labels that say which service a series is from, the first one first: OpenTelemetry's, as Prometheus 3 and older
/// ones write it, and the scrape job.
const SERVICE: [&str; 3] = ["service.name", "service_name", "job"];

/// The ends of the names that counters have, and the parts of histograms and summaries that count.
const COUNTERS: [&str; 4] = ["_total", "_bucket", "_count", "_sum"];

const NANOS_PER_MILLI: u64 = 1_000_000;

/// Gives `sink` a document for each sample of `request`. The tally says which samples cannot be stored.
///
/// # Errors
///
/// When the request cannot be read, and those of `sink`.
pub fn read<E: From<String>>(
    request: &[u8],
    sink: &mut dyn FnMut(&Document<'_>) -> Result<(), E>,
) -> Result<Tally, E> {
    let mut tally = Tally::default();
    for field in Fields::new(request) {
        if let (1, series) = field.map_err(malformed)? {
            if let Value::Bytes(series) = series {
                check(series, "a series besides its samples", &[2, 4])?;
            }
            let series = Series::read(series).map_err(malformed)?;
            series.documents(&mut tally, sink)?;
        }
    }
    Ok(tally)
}

fn malformed(_: Malformed) -> String {
    "the body is not a Prometheus remote write 1.0 request".to_owned()
}

#[derive(Default)]
struct Series {
    /// `__name__`, empty when there is none.
    name: String,
    /// The other labels.
    labels: Map<String, Json>,
    /// Values, each with its time in milliseconds after 1970.
    samples: Vec<(f64, i64)>,
    native_histograms: usize,
}

impl Series {
    fn read(message: Value<'_>) -> Result<Self, Malformed> {
        let mut series = Self::default();
        for field in Fields::new(message.bytes()?) {
            match field? {
                (1, label) => {
                    let (name, value) = label_of(label)?;
                    if name == NAME {
                        series.name = value;
                    } else {
                        series.labels.insert(name, value.into());
                    }
                }
                (2, sample) => series.samples.push(sample_of(sample)?),
                (4, _) => series.native_histograms += 1,
                _ => {}
            }
        }
        Ok(series)
    }

    fn documents<E>(
        &self,
        tally: &mut Tally,
        sink: &mut dyn FnMut(&Document<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        for _ in 0..self.native_histograms {
            tally.reject("native histograms are not stored; send classic ones");
        }
        let service = SERVICE.iter().find_map(|label| self.labels.get(*label));
        let counts = COUNTERS.iter().any(|end| self.name.ends_with(end));
        for &(value, millis) in &self.samples {
            if !value.is_finite() {
                continue;
            }
            if self.name.is_empty() {
                tally.reject("a series has no name");
                continue;
            }
            let Some(time) = time(millis) else {
                tally.reject("a sample is not from between 1970 and 2262");
                continue;
            };
            let measured = if counts {
                Measured::Sum {
                    value,
                    is_monotonic: true,
                    aggregation_temporality: CUMULATIVE,
                }
            } else {
                Measured::Gauge { value }
            };
            sink(&Document {
                timestamp: &time,
                time: &time,
                name: &self.name,
                service_name: service.and_then(Json::as_str),
                attributes: Some(&self.labels).filter(|labels| !labels.is_empty()),
                measured,
                ..Document::default()
            })?;
        }
        Ok(())
    }
}

fn label_of(message: Value<'_>) -> Result<(String, String), Malformed> {
    let mut label = (String::new(), String::new());
    for field in Fields::new(message.bytes()?) {
        match field? {
            (1, name) => label.0 = name.text()?,
            (2, value) => label.1 = value.text()?,
            _ => {}
        }
    }
    Ok(label)
}

fn sample_of(message: Value<'_>) -> Result<(f64, i64), Malformed> {
    let mut sample = (0.0, 0);
    for field in Fields::new(message.bytes()?) {
        match field? {
            (1, value) => sample.0 = value.double()?,
            (2, millis) => sample.1 = millis.varint()?.cast_signed(),
            _ => {}
        }
    }
    Ok(sample)
}

fn time(millis: i64) -> Option<String> {
    let nanos = u64::try_from(millis).ok()?.checked_mul(NANOS_PER_MILLI)?;
    instant(nanos)
}
