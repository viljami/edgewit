use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{Rules, check},
    mapping::Mappings,
};

/// Why `document` does not fit, the innermost reason.
fn refused(document: &Value) -> Option<String> {
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "f": {"type": "rank_feature"},
        "less": {"type": "rank_feature", "positive_score_impact": false},
        "s": {"type": "rank_features"},
    }}))
    .unwrap();
    let refused = check(&Rules::of(&meta), "1", document.as_object().unwrap());
    refused.err().map(|error| {
        let cause = error.detail.and_then(|detail| detail.caused_by);
        cause.map_or(error.reason, |cause| cause.reason)
    })
}

#[rstest]
#[case::number(json!({"f": 1}))]
#[case::text(json!({"f": "1.5"}))]
#[case::none(json!({"f": null}))]
#[case::one_beside_nothing(json!({"f": [null, 1]}))]
#[case::less(json!({"less": 1e37}))]
#[case::names(json!({"s": {"a": 1, "b": "2", "c": null}}))]
#[case::names_in_a_list(json!({"s": [{"a": 1}, {"b": 1}]}))]
fn numbers_above_0_fit(#[case] document: Value) {
    assert_eq!(refused(&document), None);
}

#[rstest]
#[case::flag(json!({"f": true}), "Current token (VALUE_TRUE) not numeric")]
#[case::two(json!({"f": [1, 2]}), "[rank_feature] fields do not support indexing multiple values")]
#[case::zero(json!({"f": 0}), "featureValue must be a positive normal float, got: 0.0 for feature f on field _feature")]
#[case::less(json!({"less": 0}), "featureValue must be finite, got: Infinity for feature less")]
#[case::no_object(json!({"s": 1}), "[rank_features] fields must be json objects")]
#[case::flag_with_a_name(json!({"s": {"a": true}}), "[rank_features] fields take hashes")]
#[case::zero_with_a_name(json!({"s": {"a": 0}}), "featureValue must be a positive normal float, got: 0.0 for feature a on field s")]
#[case::a_name_twice(json!({"s": [{"a": 1}, {"a": 2}]}), "[rank_features] fields do not support indexing multiple values for the same rank feature [s.a]")]
fn anything_else_is_refused(#[case] document: Value, #[case] why: &str) {
    let refused = refused(&document).unwrap();
    assert!(refused.starts_with(why), "{refused}");
}
