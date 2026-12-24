//! The document of each sample that a Prometheus sends by remote write (ADR 0190).

use edgewit_metrics::{
    Tally, remote_write,
    wire::{push_bytes, push_double, push_integer},
};
use rstest::rstest;
use serde_json::{Value, json};

/// A request of Prometheus 3.8.1 that scraped a target with a counter, a gauge, a histogram and an empty summary.
const REQUEST: &[u8] = include_bytes!("remote_write/request.snappy");

fn read(request: &[u8]) -> Result<(Vec<Value>, Tally), String> {
    let mut documents = Vec::new();
    let tally = remote_write::read(request, &mut |document| {
        documents.push(serde_json::to_value(document).unwrap());
        Ok::<_, String>(())
    })?;
    Ok((documents, tally))
}

/// A request with one series, which has `labels`, samples of `samples` (a value and its time in milliseconds) and
/// `native` native histograms.
fn series(labels: &[(&str, &str)], samples: &[(f64, i64)], native: usize) -> Vec<u8> {
    let mut series = Vec::new();
    for (name, value) in labels {
        let mut label = Vec::new();
        push_bytes(&mut label, 1, name.as_bytes());
        push_bytes(&mut label, 2, value.as_bytes());
        push_bytes(&mut series, 1, &label);
    }
    for (value, time) in samples {
        let mut sample = Vec::new();
        push_double(&mut sample, 1, *value);
        push_integer(&mut sample, 2, time.cast_unsigned());
        push_bytes(&mut series, 2, &sample);
    }
    for _ in 0..native {
        push_bytes(&mut series, 4, &[]);
    }
    let mut request = Vec::new();
    push_bytes(&mut request, 1, &series);
    request
}

#[test]
fn each_sample_of_a_prometheus_is_a_document() {
    let request = snap::raw::Decoder::new().decompress_vec(REQUEST).unwrap();
    let (documents, tally) = read(&request).unwrap();

    assert_eq!(tally, Tally::default());
    let named = |name: &str| {
        let mut found: Vec<Value> = documents
            .iter()
            .filter(|document| document["name"] == name)
            .cloned()
            .collect();
        for document in &mut found {
            let fields = document.as_object_mut().unwrap();
            let time = fields.remove("time");
            assert_eq!(fields.remove("@timestamp"), time);
            assert!(
                time.unwrap()
                    .as_str()
                    .unwrap()
                    .starts_with("2026-12-23T15:46:")
            );
            assert_eq!(fields.remove("serviceName"), Some(json!("greenhouse")));
        }
        found.sort_by_key(ToString::to_string);
        // The request holds more than one scrape.
        found.dedup();
        found
    };
    let from = json!({"instance": "127.0.0.1:9777", "job": "greenhouse"});
    let with = |label: &str, value: &str| {
        let mut labels = from.clone();
        labels[label] = json!(value);
        labels
    };
    let sum = |name: &str, value: f64, attributes: Value| {
        json!({
            "name": name, "kind": "SUM", "value": value, "attributes": attributes, "isMonotonic": true,
            "aggregationTemporality": "AGGREGATION_TEMPORALITY_CUMULATIVE",
        })
    };
    assert_eq!(
        named("temperature_celsius"),
        [
            json!({"name": "temperature_celsius", "kind": "GAUGE", "value": 21.5, "attributes": with("room", "north")})
        ]
    );
    assert_eq!(
        named("pumped_liters_total"),
        [sum("pumped_liters_total", 3.0, with("bed", "a"))]
    );
    assert_eq!(
        named("wait_seconds_bucket"),
        [
            sum("wait_seconds_bucket", 2.0, with("le", "+Inf")),
            sum("wait_seconds_bucket", 1.0, with("le", "0.5")),
        ]
    );
    assert_eq!(
        named("wait_seconds_sum"),
        [sum("wait_seconds_sum", 1.75, from.clone())]
    );
    assert_eq!(
        named("wait_seconds_count"),
        [sum("wait_seconds_count", 2.0, from.clone())]
    );
    // The quantile of a summary that measured nothing is not a number.
    assert_eq!(named("empty_seconds"), [] as [Value; 0]);
}

#[rstest]
#[case::opentelemetry(&[("service_name", "pump"), ("job", "greenhouse")], Some("pump"))]
#[case::opentelemetry_with_dots(&[("service.name", "pump"), ("service_name", "x"), ("job", "greenhouse")], Some("pump"))]
#[case::job(&[("job", "greenhouse")], Some("greenhouse"))]
#[case::none(&[("room", "north")], None)]
fn the_service_is_a_label(#[case] labels: &[(&str, &str)], #[case] service: Option<&str>) {
    let labels = [labels, &[("__name__", "up")]].concat();
    let (documents, _) = read(&series(&labels, &[(1.0, 0)], 0)).unwrap();
    assert_eq!(
        documents[0].get("serviceName").and_then(Value::as_str),
        service
    );
    assert_eq!(
        documents[0]["attributes"].as_object().unwrap().len(),
        labels.len() - 1
    );
}

/// `NaN` is a series that ended or a quantile of nothing, and an infinite value cannot be stored: no client could do
/// anything about them, so none is told.
#[test]
fn samples_that_are_no_number_are_left_out() {
    let samples = [
        (f64::NAN, 1),
        (f64::INFINITY, 2),
        (f64::NEG_INFINITY, 3),
        (0.5, 1_766_500_000_123),
    ];
    let (documents, tally) = read(&series(&[("__name__", "load")], &samples, 0)).unwrap();
    assert_eq!(tally, Tally::default());
    let time = "2025-12-23T14:26:40.123000000Z";
    assert_eq!(
        documents,
        [json!({"@timestamp": time, "time": time, "name": "load", "kind": "GAUGE", "value": 0.5})]
    );
}

#[rstest]
#[case::no_name(series(&[("job", "a")], &[(1.0, 1), (2.0, 2)], 0), 2, "a series has no name")]
#[case::native(series(&[("__name__", "wait")], &[], 1), 1, "native histograms are not stored; send classic ones")]
#[case::before_1970(series(&[("__name__", "wait")], &[(1.0, -1)], 0), 1, "a sample is not from between 1970 and 2262")]
#[case::late(series(&[("__name__", "wait")], &[(1.0, 9_223_372_036_855)], 0), 1, "a sample is not from between 1970 and 2262")]
#[case::far(series(&[("__name__", "wait")], &[(1.0, i64::MAX)], 0), 1, "a sample is not from between 1970 and 2262")]
fn what_cannot_be_a_document_says_why(
    #[case] request: Vec<u8>,
    #[case] rejected: u64,
    #[case] why: &str,
) {
    let why = why.to_owned();
    assert_eq!(read(&request), Ok((vec![], Tally { rejected, why })));
}

#[test]
fn what_is_no_request_is_refused() {
    let refused = read(b"load 1").unwrap_err();
    assert!(
        refused.contains("not a Prometheus remote write"),
        "{refused}"
    );
}

#[test]
fn a_failure_to_take_a_document_ends_the_request() {
    let request = series(&[("__name__", "load")], &[(1.0, 1), (2.0, 2)], 0);
    let mut taken = 0;
    let failed = remote_write::read(&request, &mut |_| {
        taken += 1;
        Err("full".to_owned())
    });
    assert_eq!((failed, taken), (Err("full".to_owned()), 1));
}
