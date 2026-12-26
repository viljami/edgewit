use rstest::rstest;
use serde_json::{Value, json};

use super::Definition;

const NOW: i64 = 1_767_225_600_000;

/// A transform with `changes`; a `null` takes a field away.
fn body(changes: &Value) -> Value {
    let mut transform = json!({
        "enabled": true,
        "schedule": {"interval": {"period": 1, "unit": "Minutes", "start_time": 5}},
        "description": "sales by shop",
        "source_index": "sales",
        "target_index": "shops",
        "data_selection_query": {"match_all": {}},
        "page_size": 10,
        "groups": [{"terms": {"source_field": "shop"}}],
        "aggregations": {"sum": {"sum": {"field": "price"}}},
    });
    for (name, value) in changes.as_object().unwrap() {
        if value.is_null() {
            transform.as_object_mut().unwrap().remove(name);
        } else {
            transform[name] = value.clone();
        }
    }
    json!({ "transform": transform })
}

fn parsed(changes: &Value) -> Definition {
    Definition::parse(&body(changes), NOW).unwrap()
}

#[test]
fn a_transform_is_shown_with_its_defaults() {
    let minimal = parsed(
        &json!({"enabled": null, "data_selection_query": null, "aggregations": null, "page_size": "10"}),
    );
    assert_eq!(
        minimal.render("t", None, (NOW, Some(NOW))),
        json!({
            "transform_id": "t",
            "schema_version": 31,
            "schedule": {"interval": {"start_time": 5, "period": 1, "unit": "Minutes"}},
            "metadata_id": null,
            "updated_at": NOW,
            "enabled": true,
            "enabled_at": NOW,
            "description": "sales by shop",
            "source_index": "sales",
            "data_selection_query": {"match_all": {"boost": 1.0}},
            "target_index": "shops",
            "page_size": 10,
            "groups": [{"terms": {"source_field": "shop", "target_field": "shop"}}],
            "aggregations": {},
            "continuous": false,
        })
    );
}

#[rstest]
#[case::plain(json!({"match_all": {}}), json!({"match_all": {"boost": 1.0}}))]
#[case::boosted(json!({"match_all": {"boost": 2.0}}), json!({"match_all": {"boost": 2.0}}))]
#[case::another(json!({"term": {"a": 1}}), json!({"term": {"a": 1}}))]
fn a_query_for_everything_shows_its_boost(#[case] query: Value, #[case] shown: Value) {
    let definition = parsed(&json!({"data_selection_query": query}));

    assert_eq!(definition.query, shown);
}

#[test]
fn what_is_shown_can_be_read_again() {
    let changes = json!({
        "enabled": "false", "continuous": true, "data_selection_query": {"term": {"shop": "a"}},
        "groups": [{"date_histogram": {"source_field": "at", "fixed_interval": "1h"}}],
    });
    let shown = parsed(&changes).render("t", Some("m"), (NOW, Some(NOW)));
    assert_eq!(shown["enabled_at"], Value::Null);
    let again = Definition::parse(&json!({ "transform": shown.clone() }), 0).unwrap();
    assert_eq!(again.render("t", Some("m"), (NOW, None)), shown);
}

/// Checked on OpenSearch 3.10.1, but for `scripted_metric`, which it runs, and two equal targets, which it does not
/// answer.
#[rstest]
#[case(json!({"schedule": null}), "Transform schedule is null")]
#[case(json!({"description": null}), "Transform description is null")]
#[case(json!({"source_index": null}), "Transform source index is null")]
#[case(json!({"target_index": null}), "Transform target index is null")]
#[case(json!({"page_size": null}), "Transform page size is null")]
#[case(json!({"groups": null}), "Groupings are Empty")]
#[case(json!({"groups": []}), "Groupings are Empty")]
#[case(json!({"target_index": "sales"}), "Source and target indices cannot be the same")]
#[case(json!({"page_size": 0}), "Page size must be between 1 and 10,000")]
#[case(json!({"page_size": 10_001}), "Page size must be between 1 and 10,000")]
#[case(json!({"page_size": 1001, "continuous": true}), "Page size must be between 1 and 1,000")]
#[case(json!({"foo": 1}), "Invalid field [foo] found in Transforms.")]
#[case(
    json!({"enabled": "x"}),
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case(json!({"aggregations": {"q": {"cardinality": {}}}}), "Unsupported aggregation [cardinality]")]
#[case(
    json!({"aggregations": {"q": {"scripted_metric": {}}}}),
    "Edgewit does not support the aggregation [scripted_metric]"
)]
#[case(
    json!({"groups": [
        {"terms": {"source_field": "a", "target_field": "x"}},
        {"terms": {"source_field": "b", "target_field": "x"}},
    ]}),
    "Two groups have the target field [x]"
)]
fn a_transform_that_cannot_be_used_is_refused(#[case] changes: Value, #[case] reason: &str) {
    let refusal = Definition::parse(&body(&changes), NOW).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}

#[rstest]
#[case(json!({"page_size": 10_000}), 10_000)]
#[case(json!({"page_size": 1000, "continuous": true}), 1000)]
#[case(json!({"page_size": 1}), 1)]
fn a_page_may_have_as_many_buckets(#[case] changes: Value, #[case] size: u32) {
    assert_eq!(parsed(&changes).page_size, size);
}

#[test]
fn an_update_changes_only_when_and_how_much() {
    let old = parsed(&json!({}));
    let schedule = json!({"cron": {"expression": "0 0 * * *", "timezone": "UTC"}});
    let allowed = json!({
        "enabled": false, "description": "x", "page_size": 7, "schedule": schedule
    });
    assert_eq!(old.check_update(&parsed(&allowed)), Ok(()));
}

#[rstest]
#[case(json!({"target_index": "other"}), "target_index")]
#[case(json!({"source_index": "a", "target_index": "b"}), "source_index, target_index")]
#[case(json!({"data_selection_query": {"term": {"shop": "a"}}}), "data_selection_query")]
#[case(json!({"groups": [{"terms": {"source_field": "x"}}]}), "groups")]
#[case(json!({"aggregations": {}, "continuous": true}), "aggregations, continuous")]
fn an_update_cannot_change_what_was_written(#[case] changes: Value, #[case] names: &str) {
    let refusal = parsed(&json!({}))
        .check_update(&parsed(&changes))
        .unwrap_err();
    let reason = format!("Not allowed to modify [{names}]");
    assert_eq!((refusal.status, refusal.kind), (400, "status_exception"));
    assert_eq!(refusal.reason, reason);
}
