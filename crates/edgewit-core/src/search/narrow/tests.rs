use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{catalog::IndexMeta, json_tree, search::request};

fn parsed(body: &Value) -> Result<SearchRequest, IndexError> {
    let node = json_tree::parse(&body.to_string()).unwrap();
    request::search(Some(&node), None, None)
}

#[rstest]
#[case::whole(json!(3), Some(3))]
#[case::text(json!("3"), Some(3))]
#[case::fraction(json!(3.9), Some(3))]
#[case::zero(json!(0), None)]
#[case::less_than_one(json!(0.9), None)]
#[case::below_zero(json!(-5), Some(0))]
fn terminate_after_is_a_whole_number(#[case] given: Value, #[case] limit: Option<u64>) {
    let request = parsed(&json!({"terminate_after": given})).unwrap();
    assert_eq!(request.narrow.terminate_after, limit);
}

/// The first entry that names an index counts, and what names nothing is refused unless it is a pattern.
#[rstest]
#[case::an_index(json!([{"a": 2}]), Some(&[("a", 2.0)][..]))]
#[case::a_pattern(json!([{"b": 3}, {"*": 2}]), Some(&[("a", 2.0), ("b", 3.0)][..]))]
#[case::an_object(json!({"a": 2, "b": 0.5}), Some(&[("a", 2.0), ("b", 0.5)][..]))]
#[case::a_pattern_of_nothing(json!([{"c*": 2}]), Some(&[][..]))]
#[case::a_missing_index(json!([{"a": 2}, {"c": 2}]), None)]
fn indices_boost_names_indices(#[case] given: Value, #[case] expected: Option<&[(&str, f32)]>) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    for name in ["a", "b"] {
        catalog.create(IndexMeta::new(name).unwrap()).unwrap();
    }
    let mut narrow = parsed(&json!({"indices_boost": given})).unwrap().narrow;

    let resolved = narrow.resolve(&catalog);

    let Some(expected) = expected else {
        assert_eq!(resolved.unwrap_err().reason, "no such index [c]");
        return;
    };
    let expected: BTreeMap<String, f32> = expected
        .iter()
        .map(|(name, boost)| ((*name).to_owned(), *boost))
        .collect();
    assert_eq!(narrow.boosts, expected);
}

/// What the answer says of `terminated_early`.
#[rstest]
#[case::nothing_asked(json!({}), false, None)]
#[case::only_aggregations(json!({"size": 0, "aggs": {"c": {"value_count": {"field": "n"}}}}), false, Some(true))]
#[case::aggregations_of_filtered_hits(
    json!({"size": 0, "min_score": 1, "aggs": {"c": {"value_count": {"field": "n"}}}}), false, None
)]
#[case::filtered_hits_not_counted(
    json!({"size": 0, "min_score": 1, "track_total_hits": false, "aggs": {"c": {"value_count": {"field": "n"}}}}),
    false, Some(true)
)]
#[case::stopped(json!({"terminate_after": 1}), true, Some(true))]
#[case::not_stopped(json!({"terminate_after": 1, "size": 0}), false, Some(false))]
fn terminated_early(#[case] body: Value, #[case] stopped: bool, #[case] shown: Option<bool>) {
    assert_eq!(parsed(&body).unwrap().terminated_early(stopped), shown);
}
