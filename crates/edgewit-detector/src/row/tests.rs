use rstest::rstest;
use serde_json::json;

use super::*;

fn detector(categories: &Value) -> Definition {
    let feature = |id: &str| json!({"feature_id": id, "feature_name": id, "aggregation_query": {"a": {"avg": {"field": "v"}}}});
    let body = json!({
        "name": "d", "time_field": "t", "indices": ["i"], "category_field": categories,
        "feature_attributes": [feature("x"), feature("y")],
        "detection_interval": {"period": {"interval": 1, "unit": "Seconds"}}
    });
    Definition::parse(&body).expect("a detector")
}

#[rstest]
#[case::left_out(i64::MAX, None)]
#[case::from_the_next_interval(4000, None)]
#[case::from_that_interval(3000, Some(5.0))]
#[case::from_before(0, Some(5.0))]
fn each_interval_is_a_row_with_documents_or_without(
    #[case] counted: i64,
    #[case] of_none: Option<f64>,
) {
    let bucket = |key: i64, x: f64| json!({"key": key, "doc_count": 1, "x": {"value": x}, "y": {"value": null}});
    let mut empty = bucket(3000, 5.0);
    empty["doc_count"] = json!(0);
    let answer = json!({"aggregations": {"rows": {"buckets": [bucket(0, 9.0), bucket(1000, 1.0), empty, bucket(4000, 4.0)]}}});
    let rows = rows(&detector(&json!([])), &answer, (1000, 5500), counted);
    let times: Vec<_> = rows.iter().map(|row| (row.start, row.end)).collect();
    assert_eq!(
        times,
        [(1000, 2000), (2000, 3000), (3000, 4000), (4000, 5000)]
    );
    let first: Vec<_> = rows.iter().map(|row| row.values.first().copied()).collect();
    assert_eq!(first, [Some(1.0), None, of_none, Some(4.0)]);
    assert!(rows[0].values[1].is_nan() && !rows[0].is_whole() && !rows[1].is_whole());
}

#[rstest]
#[case::empty(json!([{"doc_count": 0}, {"doc_count": 1}]), true)]
#[case::full(json!([{"doc_count": 1}, {"doc_count": 0}]), false)]
#[case::none(json!([]), true)]
fn an_answer_begins_with_documents_or_without(#[case] buckets: Value, #[case] expected: bool) {
    let answer = json!({"aggregations": {"rows": {"buckets": buckets}}});
    assert_eq!(begins_empty(&answer), expected);
}

#[test]
fn each_entity_is_a_row_of_the_same_interval() {
    let bucket =
        json!({"key": {"host": "a"}, "doc_count": 2, "x": {"value": 1.0}, "y": {"value": 2.0}});
    let answer =
        json!({"aggregations": {"entities": {"buckets": [bucket], "after_key": {"host": "a"}}}});
    let (found, after) = entities(&detector(&json!(["host"])), &answer, (5, 9));
    let entity = Entity(vec![("host".into(), "a".into())]);
    let row = Row {
        start: 5,
        end: 9,
        values: vec![1.0, 2.0],
    };
    assert!(row.is_whole());
    assert_eq!(
        (found, after),
        (vec![(entity, row)], Some(json!({"host": "a"})))
    );
    assert_eq!(
        entities(&detector(&json!(["host"])), &json!({}), (5, 9)),
        (vec![], None)
    );
}

#[rstest]
#[case::a_value(json!({"value": 2.5}), Some(2.5))]
#[case::no_value(json!({"value": null}), None)]
#[case::percentiles(json!({"values": {"50.0": 3.0}}), Some(3.0))]
#[case::one_inside(json!({"doc_count": 7, "inner": {"value": 4.0}}), Some(4.0))]
#[case::buckets(json!({"buckets": []}), None)]
fn an_aggregation_has_one_number(#[case] aggregation: Value, #[case] expected: Option<f64>) {
    assert_eq!(number(&aggregation), expected);
}
