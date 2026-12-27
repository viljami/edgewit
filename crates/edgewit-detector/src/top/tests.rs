use rstest::rstest;

use super::*;

fn detector(categories: &Value) -> Definition {
    let body =
        json!({"name": "d", "time_field": "t", "indices": ["i"], "category_field": categories});
    Definition::parse(&body).expect("a detector")
}

fn wanted(more: Value, which: Which) -> Result<Top, Refusal> {
    let mut body = json!({"start_time_ms": 1, "end_time_ms": 9});
    if let Value::Object(more) = more {
        for (name, value) in more {
            body[name] = value;
        }
    }
    Top::parse(&body, ("id", &detector(&json!(["host", "port"]))), which)
}

#[rstest]
#[case::no_time(json!({"start_time_ms": null}), "Must set both start time and end time with epoch of milliseconds")]
#[case::no_time_between(json!({"start_time_ms": 9}), "Start time should be before end time")]
#[case::another_field(json!({"category_field": ["zz"]}), "Category field zz doesn't exist for detector ID id")]
#[case::another_order(json!({"order": "zz"}), "Ordering by zz is not a valid option")]
#[case::too_many(json!({"size": 10001}), "Size cannot exceed 10000")]
#[case::none(json!({"size": 0}), "Size must be a positive integer")]
fn what_cannot_be_wanted_is_refused(#[case] more: Value, #[case] reason: &str) {
    assert_eq!(wanted(more, Which::New), Err(Refusal::bad(reason)));
}

#[test]
fn as_many_as_opensearch_allows_can_be_wanted() {
    let search = wanted(json!({"size": 10_000}), Which::New).map(|top| top.search());
    assert!(search.is_ok());
}

#[test]
fn categories_and_a_look_at_old_documents_are_needed() {
    let body = json!({"start_time_ms": 1, "end_time_ms": 9});
    let refusal =
        Top::parse(&body, ("id", &detector(&json!([]))), Which::New).expect_err("a refusal");
    assert_eq!(
        refusal.reason,
        "No category fields found for detector ID id"
    );
    let refusal = wanted(json!({}), Which::Old(None)).expect_err("a refusal");
    assert_eq!(
        (refusal.status, refusal.kind),
        (404, "resource_not_found_exception")
    );
}

#[rstest]
#[case::of_new_documents(Which::New, json!({}), None)]
#[case::of_the_last_look(Which::Old(Some("last")), json!({}), Some("last"))]
#[case::of_a_look_with_a_name(Which::Old(Some("last")), json!({"task_id": "x"}), Some("x"))]
fn results_of_one_kind_are_searched(
    #[case] which: Which,
    #[case] more: Value,
    #[case] expected: Option<&str>,
) {
    let search = wanted(more, which).expect("what is wanted").search();
    let bool = &search["query"]["bool"];
    let mut filter = vec![
        json!({"term": {"detector_id": "id"}}),
        json!({"range": {"data_end_time": {"gte": 1, "lt": 9}}}),
        json!({"range": {"anomaly_grade": {"gt": 0}}}),
    ];
    filter.extend(expected.map(|task| json!({"term": {"task_id": task}})));
    assert_eq!(bool["filter"], json!(filter));
    let without = json!([{"exists": {"field": "task_id"}}]);
    assert_eq!(bool.get("must_not"), expected.is_none().then_some(&without));
}

/// Three models: the ports 1 and 2 of `a`, and 1 of `b`.
fn answer() -> Value {
    let model = |host: &str, port: &str, count: u64, worst: f64| {
        let entity = json!([{"name": "host", "value": host}, {"name": "port", "value": port}]);
        json!({
            "doc_count": count, "worst": {"value": worst},
            "one": {"hits": {"hits": [{"_source": {"entity": entity}}]}}
        })
    };
    let models = [
        model("a", "1", 3, 0.5),
        model("a", "2", 2, 0.25),
        model("b", "1", 3, 1.0),
    ];
    json!({"aggregations": {"models": {"buckets": models}}})
}

#[rstest]
#[case::the_worst_first(json!({"size": 2}), json!([
    {"key": {"host": "b", "port": "1"}, "doc_count": 3, "max_anomaly_grade": 1.0},
    {"key": {"host": "a", "port": "1"}, "doc_count": 3, "max_anomaly_grade": 0.5}
]))]
#[case::the_most_first_by_one_field(json!({"category_field": ["host"], "order": "occurrence"}), json!([
    {"key": {"host": "a"}, "doc_count": 5, "max_anomaly_grade": 0.5},
    {"key": {"host": "b"}, "doc_count": 3, "max_anomaly_grade": 1.0}
]))]
fn models_become_buckets(#[case] more: Value, #[case] expected: Value) {
    assert_eq!(
        json!(
            wanted(more, Which::New)
                .expect("what is wanted")
                .buckets(&answer())
        ),
        expected
    );
}
