//! `_execute`: algorithms that keep nothing of what they are given (ADR 0484). The answers are those of OpenSearch 3.10.1.

use std::fmt::Write as _;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app};

const LOCALIZE: &str = "POST /_plugins/_ml/_execute/anomaly_localization";
const CALCULATE: &str = "POST /_plugins/_ml/_execute/local_sample_calculator";

const START: i64 = 1_700_000_000_000;

/// A node with the index `loc`: 800 documents, one each 10 ms. After 4 s those of `b` are five times as large, and after 6 s
/// those of `z` are 0.
#[fixture]
async fn loc(#[future(awt)] app: App) -> App {
    let keyword = json!({"type": "keyword"});
    let mapping = json!({"mappings": {"properties":
        {"ts": {"type": "date"}, "v": {"type": "double"}, "a": keyword, "b": keyword}}});
    app.done("PUT /loc", mapping).await;
    let mut lines = String::new();
    for n in 0..800_i32 {
        let a = ["a", "b", "c", "d"][usize::try_from(n % 4).expect("an index")];
        let b = ["x", "y", "z"][usize::try_from(n % 3).expect("an index")];
        let value = match (a, b) {
            (_, "z") if n >= 600 => 0.0,
            ("b", _) if n >= 400 => 5.0,
            _ => 1.0,
        } * (1.0 + f64::from(n % 5) / 4.0);
        let document = json!({"ts": START + i64::from(n) * 10, "v": value, "a": a, "b": b});
        writeln!(lines, "{{\"index\":{{}}}}\n{document}").expect("text");
    }
    let sent = app.server.post("/loc/_bulk?refresh=true").text(lines);
    sent.content_type("application/json")
        .await
        .assert_status_ok();
    app
}

/// A request about the sums of `v`, with `more`.
fn body(more: &Value) -> Value {
    let mut body = json!({
        "index_name": "loc", "attribute_field_names": ["a", "b"], "time_field_name": "ts",
        "aggregations": [{"s": {"sum": {"field": "v"}}}],
        "start_time": START, "end_time": START + 8000, "min_time_interval": 1000, "num_outputs": 3,
    });
    for (name, value) in more.as_object().expect("an object") {
        body[name] = value.clone();
    }
    body
}

/// A group in an answer.
fn group(key: &[&str], base: f64, now: f64) -> Value {
    json!({"key": key, "base_value": base, "new_value": now, "contribution_value": now - base})
}

#[rstest]
#[case::two_fields(json!({}), &json!([
    group(&["b", "y"], 13.0, 65.0), group(&["b", "x"], 12.5, 62.5),
]))]
#[case::one_field(json!({"attribute_field_names": ["a"]}), &json!([group(&["b"], 37.5, 127.5)]))]
#[case::one_shown(json!({"num_outputs": 1}), &json!([group(&["b", "y"], 13.0, 65.0)]))]
#[tokio::test]
async fn the_groups_behind_a_change_are_found(
    #[future(awt)] loc: App,
    #[case] mut more: Value,
    #[case] groups: &Value,
) {
    more["anomaly_start_time"] = json!(START + 6000);
    let answer = loc.done(LOCALIZE, body(&more)).await;
    assert_eq!(answer["results"][0]["name"], "s");
    let buckets = &answer["results"][0]["result"]["buckets"];
    assert_eq!(
        buckets[0],
        json!({"start_time": START, "end_time": START + 1000, "overall_aggregate_value": 151.0})
    );
    assert_eq!(buckets[1]["overall_aggregate_value"], 203.75);
    assert_eq!(&buckets[1]["entities"], groups);
}

#[rstest]
#[tokio::test]
async fn more_groups_than_a_page_are_all_looked_at(#[future(awt)] loc: App) {
    let mut lines = String::new();
    for n in 0..1500_i64 {
        for (at, value) in [(0, 1), (1500, n)] {
            let document = json!({"ts": START + at, "v": value, "a": format!("{n:04}")});
            writeln!(lines, "{{\"index\":{{}}}}\n{document}").expect("text");
        }
    }
    let sent = loc.server.post("/many/_bulk?refresh=true").text(lines);
    sent.content_type("application/json")
        .await
        .assert_status_ok();
    let more = json!({"index_name": "many", "attribute_field_names": ["a.keyword"], "end_time": START + 2000, "num_outputs": 2});
    let answer = loc.done(LOCALIZE, body(&more)).await;
    let entities = &answer["results"][0]["result"]["buckets"][1]["entities"];
    assert_eq!(
        entities,
        &json!([group(&["1499"], 1.0, 1499.0), group(&["1498"], 1.0, 1498.0)])
    );
}

#[rstest]
#[case::short(json!({"min_time_interval": 5000}), 400, "IllegalArgumentException", "Time range is too short")]
#[case::missing(json!({"index_name": "nope"}), 404, "IndexNotFoundException", "no such index [nope]")]
#[tokio::test]
async fn a_change_that_cannot_be_looked_for(
    #[future(awt)] loc: App,
    #[case] more: Value,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] details: &str,
) {
    let (answered, answer) = loc.call(LOCALIZE, Some(body(&more))).await;
    let error = &answer["error"];
    assert_eq!(
        (answered, &error["type"], &error["details"]),
        (status, &json!(kind), &json!(details)),
        "{answer}"
    );
}

#[rstest]
#[case::sum("sum", 6.5)]
#[case::max("max", 3.0)]
#[case::min("min", 1.0)]
#[tokio::test]
async fn numbers_are_calculated(
    #[future(awt)] app: App,
    #[case] operation: &str,
    #[case] result: f64,
) {
    let body = json!({"operation": operation, "input_data": [1, 2.5, 3]});
    assert_eq!(app.done(CALCULATE, body).await, json!({"result": result}));
}

#[rstest]
#[case::nothing(CALCULATE, json!({"operation": "sum", "input_data": []}), "reason", "empty input data")]
#[case::not_run("POST /_plugins/_ml/_execute/metrics_correlation", json!({"metrics": [[1, 2], [1, 2]]}),
    "details", "This algorithm is not enabled from settings")]
#[case::unknown("POST /_plugins/_ml/_execute/nope", json!({}), "reason", "Wrong function name")]
#[case::parameter("POST /_plugins/_ml/_execute/local_sample_calculator?async=zz", json!({}), "reason",
    "Failed to parse value [zz] as only [true] or [false] are allowed.")]
#[tokio::test]
async fn what_cannot_be_run_is_refused(
    #[future(awt)] app: App,
    #[case] request: &str,
    #[case] body: Value,
    #[case] place: &str,
    #[case] text: &str,
) {
    let (status, answer) = app.call(request, Some(body)).await;
    assert_eq!(
        (status, &answer["error"][place]),
        (400, &json!(text)),
        "{answer}"
    );
}
