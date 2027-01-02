//! What a Prometheus server answers.

use serde_json::{Map, Value, json};

use crate::Fault;

/// The label that has the name of the metric, which is no column.
const NAME: &str = "__name__";

/// The `data` of an answer of the HTTP API.
///
/// # Errors
///
/// The server refused the request, or what answers is no Prometheus.
pub fn data(status: u16, body: &[u8]) -> Result<Value, Fault> {
    if !(200..300).contains(&status) {
        return Err(Fault::of_server(format!(
            "Request to Prometheus is Unsuccessful with code: {status}. Error details: {}",
            String::from_utf8_lossy(body)
        )));
    }
    let unexpected = || {
        Fault::of_server(
            "Prometheus returned unexpected body, please verify your prometheus server setup.",
        )
    };
    let mut answer: Value = serde_json::from_slice(body).map_err(|_| unexpected())?;
    match answer["status"].as_str() {
        Some("success") => Ok(answer["data"].take()),
        Some(_) => Err(Fault::of_server(
            answer["error"].as_str().unwrap_or_default(),
        )),
        None => Err(unexpected()),
    }
}

/// The names of labels in `data`, without that of the metric.
#[must_use]
pub fn labels(data: &Value) -> Vec<String> {
    let names = data
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    names
        .filter(|name| *name != NAME)
        .map(str::to_owned)
        .collect()
}

/// A metric that a server knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metric {
    pub name: String,
    pub kind: String,
    pub unit: String,
    pub help: String,
}

/// The metrics in `data`.
#[must_use]
pub fn metrics(data: &Value) -> Vec<Metric> {
    let metrics = data.as_object().into_iter().flatten();
    let metrics = metrics.map(|(name, told)| {
        let text = |field: &str| told[0][field].as_str().unwrap_or_default().to_owned();
        Metric {
            name: name.clone(),
            kind: text("type"),
            unit: text("unit"),
            help: text("help"),
        }
    });
    metrics.collect()
}

/// The values of a series, each with the millisecond that it is of.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub labels: Map<String, Value>,
    pub values: Vec<(i64, Value)>,
}

/// The series in the `data` of a query of a range.
///
/// # Errors
///
/// The data are no series of values.
pub fn series(mut data: Value) -> Result<Vec<Series>, Fault> {
    let kind = data["resultType"].as_str().unwrap_or_default();
    if kind != "matrix" {
        return Err(Fault::new(
            500,
            "RuntimeException",
            format!(
                "Unexpected Result Type: {kind} during Prometheus Response Parsing. 'matrix' resultType is expected"
            ),
        ));
    }
    let Value::Array(found) = data["result"].take() else {
        return Ok(Vec::new());
    };
    let series = found.into_iter().map(|mut series| {
        let labels = match series["metric"].take() {
            Value::Object(labels) => labels,
            _ => Map::new(),
        };
        let values = series["values"].as_array().into_iter().flatten();
        Series {
            labels,
            values: values
                .map(|value| (millis(&value[0]), number(&value[1])))
                .collect(),
        }
    });
    Ok(series.collect())
}

/// The seconds `at` as milliseconds.
fn millis(at: &Value) -> i64 {
    let (whole, part) = match at.as_f64() {
        Some(at) => (at.trunc(), (at.fract() * 1000.0).round()),
        None => return 0,
    };
    let read = |number: f64| format!("{number:.0}").parse::<i64>().unwrap_or_default();
    read(whole).saturating_mul(1000).saturating_add(read(part))
}

/// A value, which Prometheus writes as a text. What is no number in JSON, `NaN` and infinity, is `null`.
fn number(value: &Value) -> Value {
    let number = value.as_str().and_then(|text| text.parse::<f64>().ok());
    number.or_else(|| value.as_f64()).into()
}

/// The exemplars in `data`: the labels of each series, and its exemplars with their times as `shown` writes milliseconds.
#[must_use]
pub fn exemplars(data: &Value, shown: &dyn Fn(i64) -> String) -> Vec<(Value, Value)> {
    let found = data.as_array().into_iter().flatten().map(|series| {
        let exemplars = series["exemplars"].as_array().into_iter().flatten();
        let exemplars = exemplars.map(|exemplar| {
            json!({
                "labels": exemplar["labels"],
                "value": number(&exemplar["value"]),
                "timestamp": shown(millis(&exemplar["timestamp"])),
            })
        });
        (
            series["seriesLabels"].clone(),
            exemplars.collect::<Vec<_>>().into(),
        )
    });
    found.collect()
}

#[cfg(test)]
mod tests;
