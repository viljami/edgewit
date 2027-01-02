use rstest::rstest;
use serde_json::{Value, json};

use super::{Metric, data, exemplars, labels, metrics, series};
use crate::Fault;

#[test]
fn the_data_of_an_answer_are_read() {
    let body = json!({"status": "success", "data": ["__name__", "job"]}).to_string();
    let read = data(200, body.as_bytes()).expect("data");
    assert_eq!(labels(&read), ["job"]);
    assert_eq!(data(200, br#"{"status": "success"}"#), Ok(Value::Null));
}

#[rstest]
#[case::refused(
    400,
    r#"{"status":"error"}"#,
    r#"Request to Prometheus is Unsuccessful with code: 400. Error details: {"status":"error"}"#
)]
#[case::elsewhere(
    302,
    "",
    "Request to Prometheus is Unsuccessful with code: 302. Error details: "
)]
#[case::error(200, r#"{"status":"error","error":"parse error"}"#, "parse error")]
#[case::page(
    200,
    "<html>",
    "Prometheus returned unexpected body, please verify your prometheus server setup."
)]
#[case::other(
    200,
    "{}",
    "Prometheus returned unexpected body, please verify your prometheus server setup."
)]
fn a_server_that_answers_otherwise_is_at_fault(
    #[case] status: u16,
    #[case] body: &str,
    #[case] why: &str,
) {
    assert_eq!(data(status, body.as_bytes()), Err(Fault::of_server(why)));
}

#[test]
fn metrics_are_read_with_what_they_are() {
    let read = metrics(
        &json!({"pump_pressure": [{"type": "gauge", "help": "In bar", "unit": "bar"}], "up": []}),
    );
    let metric = |name: &str, kind: &str, unit: &str, help: &str| Metric {
        name: name.to_owned(),
        kind: kind.to_owned(),
        unit: unit.to_owned(),
        help: help.to_owned(),
    };
    assert_eq!(
        read,
        [
            metric("pump_pressure", "gauge", "bar", "In bar"),
            metric("up", "", "", "")
        ]
    );
}

#[test]
fn series_have_their_values_by_the_millisecond() {
    let found = json!({"resultType": "matrix", "result": [
        {"metric": {"job": "north"}, "values": [[1_704_067_200, "1"], [1_704_067_215.5, "2.5"], [1_704_067_230.789, "NaN"], [0, "+Inf"]]},
        {}
    ]});
    let found = series(found).expect("series");
    assert_eq!(found[0].labels["job"], "north");
    assert_eq!(
        found[0].values,
        [
            (1_704_067_200_000, json!(1.0)),
            (1_704_067_215_500, json!(2.5)),
            (1_704_067_230_789, Value::Null),
            (0, Value::Null)
        ]
    );
    assert!(found[1].values.is_empty() && found[1].labels.is_empty());
    assert_eq!(series(json!({"resultType": "matrix"})), Ok(Vec::new()));
    let fault = series(json!({"resultType": "vector", "result": []})).expect_err("refused");
    assert_eq!((fault.status, fault.kind), (500, "RuntimeException"));
    assert_eq!(
        fault.details,
        "Unexpected Result Type: vector during Prometheus Response Parsing. 'matrix' resultType is expected"
    );
}

#[test]
fn exemplars_are_read_with_their_labels() {
    let found = json!([{"seriesLabels": {"job": "north"},
                        "exemplars": [{"labels": {"traceID": "t"}, "value": "6", "timestamp": 1_600_096_945.479}]}]);
    let shown = exemplars(&found, &|millis| millis.to_string());
    let expected =
        json!([{"labels": {"traceID": "t"}, "value": 6.0, "timestamp": "1600096945479"}]);
    assert_eq!(shown, [(json!({"job": "north"}), expected)]);
}
