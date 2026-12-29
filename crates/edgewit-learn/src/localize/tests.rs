use rstest::rstest;
use serde_json::{Value, json};

use super::{Request, values};

/// A request with `more` in place of what it has; `null` takes something out.
pub(super) fn body(more: &Value) -> Value {
    let mut body = json!({
        "index_name": "logs", "attribute_field_names": ["host", "code"], "time_field_name": "ts",
        "aggregations": [{"load": {"sum": {"field": "n"}}}],
        "start_time": 1000, "end_time": 9000, "min_time_interval": 1000, "num_outputs": 2,
    });
    let fields = body.as_object_mut().expect("an object");
    for (name, value) in more.as_object().expect("an object") {
        if value.is_null() {
            fields.remove(name);
        } else {
            fields.insert(name.clone(), value.clone());
        }
    }
    body
}

pub(super) fn request(more: &Value) -> Request {
    Request::read(&body(more)).expect("a request")
}

#[rstest]
#[case::eight(json!({"min_time_interval": 10}),
    &[(1000, 2000), (2000, 3000), (3000, 4000), (4000, 5000), (5000, 6000), (6000, 7000), (7000, 8000), (8000, 9000)])]
#[case::as_long_as_asked(json!({"min_time_interval": 3000}), &[(1000, 5000), (5000, 9000)])]
#[case::just_two(json!({"min_time_interval": 4000}), &[(1000, 5000), (5000, 9000)])]
#[case::a_millisecond(json!({"min_time_interval": 1, "end_time": 1002}), &[(1000, 1001), (1001, 1002)])]
#[case::since(json!({"anomaly_start_time": 7000}), &[(1000, 2000), (7000, 8000), (8000, 9000)])]
#[case::seven_since(json!({"anomaly_start_time": 2000, "min_time_interval": 10}),
    &[(1000, 2000), (2000, 3000), (3000, 4000), (4000, 5000), (5000, 6000), (6000, 7000), (7000, 8000), (8000, 9000)])]
#[case::since_the_beginning(json!({"anomaly_start_time": 1000, "min_time_interval": 4000}),
    &[(-3000, 1000), (1000, 5000), (5000, 9000)])]
#[case::since_shortly(json!({"anomaly_start_time": 8900}), &[(1000, 2000), (8900, 9900)])]
fn time_is_cut_into_stretches(#[case] more: Value, #[case] expected: &[(i64, i64)]) {
    assert_eq!(request(&more).stretches().as_deref(), Ok(expected));
}

#[test]
fn two_stretches_need_time() {
    let found = request(&json!({"min_time_interval": 4001})).stretches();

    let fault = found.expect_err("too short");
    assert_eq!(
        (fault.status, fault.reason.as_str()),
        (400, "Time range is too short")
    );
}

#[rstest]
#[case::changed(json!({}), &[100.0, 100.9, 101.1, 98.9, 0.0], &[2, 3, 4])]
#[case::from_nothing(json!({}), &[0.0, 0.0, 1.0], &[2])]
#[case::since(json!({"anomaly_start_time": 3000}), &[1.0, 1.0, 1.0, 1.0], &[2, 3])]
#[case::since_an_end(json!({"anomaly_start_time": 4000}), &[1.0, 1.0, 1.0, 1.0], &[3])]
#[case::nothing(json!({}), &[], &[])]
fn the_stretches_that_differ_are_found(
    #[case] more: Value,
    #[case] values: &[f64],
    #[case] expected: &[usize],
) {
    let stretches = [
        (0, 1000),
        (2000, 3000),
        (3000, 4000),
        (4000, 5000),
        (5000, 6000),
    ];

    assert_eq!(request(&more).changed(&stretches, values), expected);
}

#[test]
fn searches_ask_for_every_stretch() {
    let request = request(&json!({"filter_query": {"term": {"env": "live"}}}));
    let stretches = [(0, 10), (20, 30)];
    let ranges = json!([{"range": {"ts": {"gte": 0, "lte": 10}}}, {"range": {"ts": {"gte": 20, "lte": 30}}}]);
    let query = json!({"bool": {"filter": [
        {"bool": {"should": ranges, "minimum_should_match": 1}}, {"term": {"env": "live"}},
    ]}});
    let each = json!({"stretches": {"filters": {"filters": ranges}, "aggs": {"load": {"sum": {"field": "n"}}}}});
    let mut groups = json!({"composite": {"size": 1000, "sources": [
        {"host": {"terms": {"field": "host"}}}, {"code": {"terms": {"field": "code"}}},
    ]}, "aggs": each});

    let metric = &request.metrics[0];
    assert_eq!(
        request.overall(&stretches, metric),
        json!({"size": 0, "query": query, "aggs": each})
    );
    assert_eq!(
        request.grouped(&stretches, metric, None),
        json!({"size": 0, "query": query, "aggs": {"groups": groups}})
    );
    let after = json!({"host": "a", "code": 1});
    groups["composite"]["after"] = after.clone();
    assert_eq!(
        request.grouped(&stretches, metric, Some(&after)),
        json!({"size": 0, "query": query, "aggs": {"groups": groups}})
    );
}

#[test]
fn a_metric_is_one_number() {
    let found = json!({"stretches": {"buckets": [
        {"doc_count": 2, "a": {"value": 1.5}, "b": {"buckets": []}}, {"doc_count": 0, "a": {"value": null}, "b": {"buckets": []}},
    ]}});

    assert_eq!(values(&found, "a"), Ok(vec![(2, 1.5), (0, 0.0)]));
    let fault = values(&found, "b").expect_err("no number");
    assert_eq!(fault.reason, "The aggregation [b] does not give one number");
}

#[rstest]
#[case::index(json!({"index_name": null}), "The field [index_name] is required")]
#[case::empty_index(json!({"index_name": ""}), "The field [index_name] is required")]
#[case::time(json!({"time_field_name": null}), "The field [time_field_name] is required")]
#[case::no_groups(json!({"attribute_field_names": []}), "The field [attribute_field_names] is required")]
#[case::one_group(json!({"attribute_field_names": "host"}),
    "Failed to parse object: expecting token of type [START_ARRAY] but found [VALUE_STRING]")]
#[case::no_metric(json!({"aggregations": [{}]}), "The field [aggregations] is required")]
#[case::a_metric(json!({"aggregations": {"a": {}}}),
    "Failed to parse object: expecting token of type [START_ARRAY] but found [START_OBJECT]")]
#[case::a_text(json!({"aggregations": ["a"]}),
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_STRING]")]
#[case::twice(json!({"aggregations": [{"a": {}}, {"a": {}}]}),
    "Two sibling aggregations cannot have the same name: [a]")]
#[case::filter(json!({"filter_query": []}),
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]")]
#[case::no_interval(json!({"min_time_interval": null}), "The field [min_time_interval] has to be more than 0")]
#[case::interval(json!({"min_time_interval": 0}), "The field [min_time_interval] has to be more than 0")]
#[case::none_shown(json!({"num_outputs": 0}), "The field [num_outputs] has to be from 1 to 10000")]
#[case::many_shown(json!({"num_outputs": 10_001}), "The field [num_outputs] has to be from 1 to 10000")]
#[case::a_text_for_a_time(json!({"start_time": "now"}), "Long value passed as String")]
#[case::a_fraction(json!({"end_time": 0.5}), "0.5 cannot be converted to Long without data loss")]
fn it_is_refused(#[case] more: Value, #[case] reason: &str) {
    let fault = Request::read(&body(&more)).expect_err("refused");

    assert_eq!((fault.status, fault.reason.as_str()), (400, reason));
}
