//! The document of each data point that an OpenTelemetry client sends (ADR 0175). Its fields are those of OpenSearch
//! Data Prepper's `metrics-otel-v1` documents.

use edgewit_metrics::{Tally, otlp, wire::push_bytes};
use rstest::rstest;
use serde_json::{Value, json};

/// One request in both formats, written by OpenTelemetry's own Python library (opentelemetry-proto 1.46.2).
const PROTOBUF: &[u8] = include_bytes!("otlp/request.pb");
const JSON: &[u8] = include_bytes!("otlp/request.json");

/// When the requests came: 2025-12-23T14:27:00Z.
const NOW: u64 = 1_766_500_020_000_000_000;

type Read = Result<(Vec<Value>, Tally), String>;

fn from_protobuf(request: &[u8]) -> Read {
    let mut documents = Vec::new();
    let tally = otlp::from_protobuf(request, NOW, &mut |document| {
        documents.push(serde_json::to_value(document).unwrap());
        Ok::<_, String>(())
    })?;
    Ok((documents, tally))
}

fn from_json(request: &[u8]) -> Read {
    let mut documents = Vec::new();
    let tally = otlp::from_json(request, NOW, &mut |document| {
        documents.push(serde_json::to_value(document).unwrap());
        Ok::<_, String>(())
    })?;
    Ok((documents, tally))
}

/// What the only metric, `metric`, of a request in JSON becomes.
fn metric(metric: &Value) -> (Vec<Value>, Tally) {
    let request = json!({"resourceMetrics": [{"scopeMetrics": [{"metrics": [metric]}]}]});
    from_json(request.to_string().as_bytes()).unwrap()
}

/// The fields of `document` that only its kind of metric has.
fn measured(document: &Value) -> Value {
    let mut fields = document.as_object().expect("an object").clone();
    for common in [
        "@timestamp",
        "time",
        "resource",
        "instrumentationScope",
        "schemaUrl",
        "serviceName",
    ] {
        fields.remove(common);
    }
    fields.into()
}

#[rstest]
#[case::protobuf(from_protobuf, PROTOBUF)]
#[case::json(from_json, JSON)]
fn each_data_point_is_a_document(#[case] read: fn(&[u8]) -> Read, #[case] request: &[u8]) {
    let (mut documents, tally) = read(request).unwrap();
    assert_eq!(tally, Tally::default());
    documents.sort_by(|a, b| {
        let key = |document: &Value| (document["name"].to_string(), document["value"].as_f64());
        key(a).partial_cmp(&key(b)).unwrap()
    });
    let time = "2025-12-23T14:26:40.123456789Z";
    for document in &documents {
        assert_eq!(document["@timestamp"], time);
        assert_eq!(document["time"], time);
        assert_eq!(document["serviceName"], "greenhouse");
        assert_eq!(document["schemaUrl"], "https://example.org/scope");
        assert_eq!(
            document["resource"],
            json!({
                "attributes": {"service.name": "greenhouse", "cores": 4},
                "droppedAttributesCount": 1,
                "schemaUrl": "https://example.org/resource",
            })
        );
        assert_eq!(
            document["instrumentationScope"],
            json!({"name": "sensors", "version": "1.2", "attributes": {"wired": true}, "droppedAttributesCount": 2})
        );
    }
    let measured: Vec<Value> = documents.iter().map(measured).collect();
    let started = "2025-12-23T14:25:40.000000000Z";
    let no_bound = 3.402_823_466_385_288_6e38;
    let expected = [
        json!({
            "name": "latency", "unit": "ms", "kind": "HISTOGRAM", "startTime": started,
            "attributes": {"path": "/"}, "flags": 6,
            "aggregationTemporality": "AGGREGATION_TEMPORALITY_DELTA",
            "count": 6, "sum": 170.5, "min": 2.0, "max": 120.0,
            "bucketCounts": 4, "bucketCountsList": [1, 0, 3, 2],
            "explicitBoundsCount": 3, "explicitBounds": [5.0, 10.0, 50.0],
            "exemplars": [{"time": time, "value": 100.5}],
            "buckets": [
                {"min": -no_bound, "max": 5.0, "count": 1},
                {"min": 10.0, "max": 50.0, "count": 3},
                {"min": 50.0, "max": no_bound, "count": 2},
            ],
        }),
        json!({
            "name": "openings", "unit": "1", "kind": "SUM", "startTime": started,
            "aggregationTemporality": "AGGREGATION_TEMPORALITY_CUMULATIVE",
            "isMonotonic": true, "value": 42.0,
            "exemplars": [{
                "time": time, "value": 1.0, "attributes": {"door": "east"},
                "spanId": "00f067aa0ba902b7", "traceId": "4bf92f3577b34da6a3ce929d0e0e4736",
            }],
        }),
        json!({
            "name": "pressure", "kind": "EXPONENTIAL_HISTOGRAM", "flags": 2,
            "aggregationTemporality": "AGGREGATION_TEMPORALITY_CUMULATIVE",
            "attributes": {"pump": 2}, "exemplars": [{"value": 3.5}], "min": -5.0, "max": 3.5,
            "count": 9, "sum": 12.0, "scale": -1, "zeroCount": 1, "zeroThreshold": 0.03125,
            "positiveOffset": -2, "positive": [4, 0, 300],
            "positiveBuckets": [
                {"min": 0.0625, "max": 0.25, "count": 4},
                {"min": 1.0, "max": 4.0, "count": 300},
            ],
            "negativeOffset": 1, "negative": [1],
            "negativeBuckets": [{"min": -16.0, "max": -4.0, "count": 1}],
        }),
        json!({
            "name": "temperature", "kind": "GAUGE", "value": -7.0, "unit": "Cel", "flags": 4,
            "description": "Air temperature", "metadata": {"origin": "dht22"},
        }),
        json!({
            "name": "temperature", "kind": "GAUGE", "value": 21.5, "unit": "Cel",
            "description": "Air temperature", "metadata": {"origin": "dht22"},
            "attributes": {
                "room": "north", "height": 1.5, "tags": ["a", "b"], "at": {"row": -3}, "raw": "AP8=",
            },
        }),
        json!({
            "name": "wait", "kind": "SUMMARY", "attributes": {"gate": "b"}, "flags": 8, "count": 3, "sum": 6.0,
            "quantiles": [{"quantile": 0.5, "value": 2.0}], "quantileValuesCount": 1,
        }),
    ];
    assert_eq!(measured, expected);
}

/// Points that hold nothing are left out, and those that cannot be a document are counted.
#[test]
fn points_without_a_measurement_are_counted_or_left_out() {
    let (documents, tally) = metric(&json!({"name": "load", "gauge": {"dataPoints": [
        {"asDouble": 1.0, "flags": 2},
        {"asDouble": "NaN"},
        {"asDouble": "-Infinity"},
        {},
        {"asDouble": 1.0, "flags": 3},
        {"asInt": 1, "timeUnixNano": "9223372036854775808"},
    ]}}));
    let now = "2025-12-23T14:27:00.000000000Z";
    assert_eq!(
        documents,
        [
            json!({"@timestamp": now, "time": now, "name": "load", "kind": "GAUGE", "value": 1.0, "flags": 2})
        ]
    );
    let why = "a data point has no finite value".to_owned();
    assert_eq!(tally, Tally { rejected: 4, why });
}

#[rstest]
#[case::unknown_kind(json!({"name": "load", "heatmap": {}}), "a metric has no data this release knows")]
#[case::late(json!({"gauge": {"dataPoints": [{"asInt": 1, "timeUnixNano": "9223372036854775808"}]}}), "a data point is from after the year 2262")]
#[case::buckets(json!({"histogram": {"dataPoints": [{"bucketCounts": ["1"], "explicitBounds": [1]}]}}), "a histogram does not have one bucket more than it has bounds")]
#[case::bounds_alone(json!({"histogram": {"dataPoints": [{"explicitBounds": [1]}]}}), "a histogram does not have one bucket more than it has bounds")]
#[case::bound(json!({"histogram": {"dataPoints": [{"bucketCounts": ["1", "2"], "explicitBounds": ["Infinity"]}]}}), "a histogram has a bound that is no finite number")]
fn what_cannot_be_a_document_says_why(#[case] data: Value, #[case] why: &str) {
    let why = why.to_owned();
    assert_eq!(metric(&data), (vec![], Tally { rejected: 1, why }));
}

/// `AggregationTemporality` has these numbers; its names are let through.
#[rstest]
#[case(json!("AGGREGATION_TEMPORALITY_DELTA"), "AGGREGATION_TEMPORALITY_DELTA")]
#[case(json!("AGGREGATION_TEMPORALITY_CUMULATIVE"), "AGGREGATION_TEMPORALITY_CUMULATIVE")]
#[case(json!(0), "AGGREGATION_TEMPORALITY_UNSPECIFIED")]
#[case(json!(1), "AGGREGATION_TEMPORALITY_DELTA")]
#[case(json!(2), "AGGREGATION_TEMPORALITY_CUMULATIVE")]
fn a_histogram_may_have_no_buckets(#[case] temporality: Value, #[case] name: &str) {
    let (documents, tally) = metric(&json!({"histogram": {
        "aggregationTemporality": temporality,
        "dataPoints": [{"count": "3", "sum": "NaN", "min": 0, "timeUnixNano": 1}],
    }}));
    assert_eq!(tally.rejected, 0);
    let expected =
        json!({"kind": "HISTOGRAM", "count": 3, "min": 0.0, "aggregationTemporality": name});
    for (field, value) in expected.as_object().unwrap() {
        assert_eq!(&documents[0][field], value, "{field}");
    }
    assert_eq!(documents[0].get("sum"), None);
    assert_eq!(documents[0]["buckets"], json!([]));
}

#[test]
fn a_failure_to_take_a_document_ends_the_request() {
    let mut taken = 0;
    let failed = otlp::from_protobuf(PROTOBUF, NOW, &mut |_| {
        taken += 1;
        Err("full".to_owned())
    });
    assert_eq!((failed, taken), (Err("full".to_owned()), 1));
}

#[test]
fn a_request_that_ends_early_is_refused() {
    // The request is one message, so all of it but its last byte is a message cut short.
    let refused = from_protobuf(&PROTOBUF[..PROTOBUF.len() - 1]).unwrap_err();
    assert!(refused.contains("not OTLP"), "{refused}");
    let refused = from_json(&JSON.trim_ascii_end()[1..]).unwrap_err();
    assert!(refused.contains("not JSON"), "{refused}");
}

/// A message whose only field, `number`, is `bytes`.
fn field(number: u64, bytes: &[u8]) -> Vec<u8> {
    let mut message = Vec::new();
    push_bytes(&mut message, number, bytes);
    message
}

/// Nesting without end would take the stack of the thread that reads it.
#[rstest]
#[case::lists(|value: &[u8]| field(5, &field(1, value)))]
#[case::objects(|value: &[u8]| field(6, &field(1, &field(2, value))))]
fn values_nest_only_so_deep(#[case] nest: fn(&[u8]) -> Vec<u8>) {
    let request = |depth: usize| {
        let value = (0..depth).fold(field(1, b"deep"), |value, _| nest(&value));
        let resource = field(1, &field(1, &field(2, &value)));
        field(1, &resource)
    };
    assert!(from_protobuf(&request(49)).is_ok());
    assert!(from_protobuf(&request(50)).is_err());
    assert!(from_protobuf(&request(1000)).is_err());
}
