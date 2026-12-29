use serde_json::{Value, json};

use super::{
    super::{PAGE, tests::request},
    Groups,
};

/// A group with its metric in the first and in a later stretch.
fn group(host: &str, code: i32, before: f64, now: f64) -> Value {
    json!({"key": {"host": host, "code": code}, "stretches": {"buckets": [
        {"doc_count": 1, "load": {"value": before}}, {"doc_count": 1, "load": {"value": now}},
    ]}})
}

fn answer(groups: &[Value]) -> Value {
    json!({"aggregations": {"groups": {"buckets": groups}}})
}

fn changes(shown: &[Value]) -> Vec<Option<f64>> {
    let changes = shown.iter();
    changes
        .map(|group| group["contribution_value"].as_f64())
        .collect()
}

#[test]
fn the_groups_that_changed_most_come_first() {
    let request = request(&json!({}));
    let mut groups = Groups::new(&request, "load", 10.0, &[30.0]);

    let mut first = answer(&[group("a", 1, 1.0, 2.0), group("b", 1, 1.0, 9.0)]);
    let after = json!({"host": "b", "code": 1});
    first["aggregations"]["groups"]["after_key"] = after.clone();
    assert_eq!(groups.add(&first), Ok(Some(after)));
    let last = answer(&[group("b", 2, 1.0, 5.0), group("c", 1, 7.0, 1.0)]);
    assert_eq!(groups.add(&last), Ok(None));

    assert_eq!(
        groups.show(),
        [[
            json!({"key": ["b", "1"], "contribution_value": 8.0, "base_value": 1.0, "new_value": 9.0}),
            json!({"key": ["b", "2"], "contribution_value": 4.0, "base_value": 1.0, "new_value": 5.0}),
        ]]
    );
}

#[test]
fn only_changes_the_same_way_are_shown() {
    let request = request(&json!({}));
    let found = answer(&[
        group("a", 1, 5.0, 1.0),
        group("b", 1, 1.0, 2.0),
        group("c", 1, 9.0, 3.0),
    ]);
    // As in OpenSearch, those of a metric above 0 are kept that fell least.
    let mut above = Groups::new(&request, "load", 15.0, &[6.0]);
    let mut below = Groups::new(&request, "load", 15.0, &[-6.0]);
    let mut nothing = Groups::new(&request, "load", 15.0, &[0.0]);

    assert_eq!(above.add(&found), Ok(None));
    assert_eq!(below.add(&found), Ok(None));
    assert_eq!(nothing.add(&found), Ok(None));

    let shown = |groups: Groups| changes(&groups.show()[0]);
    assert_eq!(shown(above), [Some(-4.0)]);
    assert_eq!(shown(below), [Some(-6.0), Some(-4.0)]);
    assert_eq!(shown(nothing), [Some(-6.0), Some(-4.0)]);
}

#[test]
fn a_group_without_documents_in_a_stretch_is_not_of_it() {
    let request = request(&json!({}));
    let mut gone = group("a", 1, 0.0, 5.0);
    gone["stretches"]["buckets"][1]["doc_count"] = json!(0);
    let mut groups = Groups::new(&request, "load", 1.0, &[6.0]);

    assert_eq!(groups.add(&answer(&[gone])), Ok(None));

    assert_eq!(groups.show(), [Vec::<Value>::new()]);
}

#[test]
fn of_many_groups_few_are_kept() {
    let request = request(&json!({}));
    let mut groups = Groups::new(&request, "load", 0.0, &[1.0]);
    let page = |from: i32| {
        let groups = (from..from + 1000).map(|n| group("a", n, 0.0, f64::from(n)));
        answer(&groups.collect::<Vec<_>>())
    };

    for from in [2000, 0, 1000] {
        assert_eq!(groups.add(&page(from)), Ok(None));
        assert!(groups.found[0].groups.len() < 2 + PAGE);
    }

    assert_eq!(changes(&groups.show()[0]), [Some(2999.0), Some(2998.0)]);
}

#[test]
fn a_metric_that_is_no_number_is_refused() {
    let request = request(&json!({}));
    let mut groups = Groups::new(&request, "other", 0.0, &[1.0]);

    let fault = groups.add(&answer(&[group("a", 1, 0.0, 1.0)]));

    assert_eq!(
        fault.map_err(|fault| fault.reason),
        Err("The aggregation [other] does not give one number".to_owned())
    );
}
