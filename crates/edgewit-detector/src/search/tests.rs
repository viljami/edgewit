use super::*;

fn detector(categories: &Value) -> Definition {
    let body = json!({
        "name": "d", "time_field": "t", "indices": ["i"], "category_field": categories,
        "filter_query": {"term": {"a": 1}},
        "feature_attributes": [
            {"feature_id": "x", "feature_name": "x", "aggregation_query": {"a": {"avg": {"field": "v"}}}},
            {"feature_id": "y", "feature_name": "y", "feature_enabled": false, "aggregation_query": {"a": {}}}
        ],
        "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    Definition::parse(&body).expect("a detector")
}

fn entity() -> Entity {
    Entity(vec![("host".into(), "a".into())])
}

#[test]
fn rows_are_buckets_that_begin_where_the_first_one_does() {
    let search = rows(&detector(&json!([])), Some(&entity()), (61_500, 181_500));
    let expected = json!({
        "size": 0,
        "track_total_hits": false,
        "query": {"bool": {"filter": [
            {"term": {"a": 1}},
            {"term": {"host": {"value": "a"}}},
            {"range": {"t": {"gte": 61500, "lt": 181_500, "format": "epoch_millis"}}}
        ]}},
        "aggregations": {"rows": {
            "date_histogram": {"field": "t", "fixed_interval": "60000ms", "offset": "1500ms", "min_doc_count": 0, "extended_bounds": {"min": 61500, "max": 181_499}},
            "aggregations": {"x": {"avg": {"field": "v"}}}
        }}
    });
    assert_eq!(search, expected);
}

#[test]
fn entities_come_in_pages() {
    let detector = detector(&json!(["host", "ip"]));
    let first = &entities(&detector, (0, 1), None)["aggregations"]["entities"];
    let sources =
        json!([{"host": {"terms": {"field": "host"}}}, {"ip": {"terms": {"field": "ip"}}}]);
    assert_eq!(
        first["composite"],
        json!({"size": 1000, "sources": sources})
    );
    assert_eq!(first["aggregations"], json!({"x": {"avg": {"field": "v"}}}));
    let after = json!({"host": "a", "ip": "1.1.1.1"});
    let next = &entities(&detector, (0, 1), Some(&after))["aggregations"]["entities"];
    assert_eq!(next["composite"]["after"], after);
}

#[test]
fn all_documents_are_asked_for_their_times_and_features() {
    let detector = detector(&json!([]));
    let filter = json!({"bool": {"filter": [{"term": {"a": 1}}]}});
    let found = times(&detector, None);
    let ends = json!({"oldest": {"min": {"field": "t"}}, "newest": {"max": {"field": "t"}}});
    assert_eq!((&found["query"], &found["aggregations"]), (&filter, &ends));
    let whole = everything(&detector);
    let features = json!({"x": {"avg": {"field": "v"}}});
    assert_eq!(
        (&whole["query"], &whole["aggregations"]),
        (&filter, &features)
    );
}

#[test]
fn times_are_found_when_there_are_documents() {
    let answer = |oldest: Value| json!({"aggregations": {"oldest": {"value": oldest}, "newest": {"value": 1.798e12}}});
    assert_eq!(
        found_times(&answer(json!(5.0))),
        Some((5, 1_798_000_000_000))
    );
    assert_eq!(found_times(&answer(Value::Null)), None);
}

#[test]
fn entities_are_counted_by_one_field_or_by_two() {
    let one = &count_entities(&detector(&json!(["host"])))["aggregations"]["entities"];
    assert_eq!(*one, json!({"cardinality": {"field": "host"}}));
    let two = &count_entities(&detector(&json!(["host", "ip"])))["aggregations"]["entities"];
    let sources =
        json!([{"host": {"terms": {"field": "host"}}}, {"ip": {"terms": {"field": "ip"}}}]);
    assert_eq!(
        *two,
        json!({"composite": {"size": 10_000, "sources": sources}})
    );
    let counted =
        |entities: Value| entities_counted(&json!({"aggregations": {"entities": entities}}));
    assert_eq!(counted(json!({"value": 7})), 7);
    assert_eq!(counted(json!({"buckets": [1, 2]})), 2);
    assert_eq!(counted(json!({})), 0);
}
