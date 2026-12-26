//! The detectors that OpenSearch refuses, and its words for why. Some of them have the status 500 there, and all 400 in
//! Edgewit, as they are mistakes of the request.

use rstest::rstest;
use serde_json::{Value, json};

use super::{API, detector, readings};
use crate::{call::refused, index::delete_index_quietly};

fn feature(aggregation: &Value) -> Value {
    json!({"feature_attributes": [
        {"feature_name": "v", "feature_enabled": true, "aggregation_query": {"v": aggregation}}
    ]})
}

#[rstest]
#[case::no_name(json!({"name": null}), "name should be set")]
#[case::a_long_name(json!({"name": "x".repeat(65)}), "Name should be shortened. The maximum limit is 64 characters.")]
#[case::no_time(json!({"time_field": null}), "Time field should be set")]
#[case::no_indices(json!({"indices": null}), "Indices should be set")]
#[case::another_index_for_results(
    json!({"result_index": "foo"}),
    "Result index must start with opensearch-ad-plugin-result-"
)]
#[case::three_categories(
    json!({"category_field": ["host", "x", "v"]}),
    "Currently we only support up to 2 categorical field/s in order to bound system resource consumption."
)]
#[case::no_shingles(
    json!({"shingle_size": 0}),
    "Suggested shingle size must be between 1 and 128. Got 0."
)]
#[case::no_recency(
    json!({"recency_emphasis": 1}),
    "Recency emphasis must be an integer greater than 1."
)]
#[case::a_rule_for_another_feature(
    json!({"rules": [{"action": "IGNORE_ANOMALY", "conditions": [
        {"feature_name": "zz", "threshold_type": "ACTUAL_OVER_EXPECTED_MARGIN", "operator": "LTE", "value": 1}
    ]}]}),
    "Suppression Rule Error: Feature \"zz\" specified in a suppression rule does not exist."
)]
#[case::a_category_that_is_a_number(
    json!({"category_field": ["v"]}),
    "Categorical field v must be of type keyword or ip."
)]
#[tokio::test]
async fn a_detector_that_makes_no_sense_is_refused(#[case] changes: Value, #[case] reason: &str) {
    let index = readings("detector-refused").await;

    let refusal = refused("POST", API, Some(&detector(&index, &changes))).await;

    delete_index_quietly(&index).await;
    assert!([400, 500].contains(&refusal.0), "{refusal:?}");
    assert_eq!(refusal.2, reason);
}

#[tokio::test]
async fn a_feature_that_finds_nothing_is_refused() {
    let index = readings("detector-empty").await;
    let nothing = feature(&json!({"avg": {"field": "nope"}}));

    let refusal = refused("POST", API, Some(&detector(&index, &nothing))).await;

    delete_index_quietly(&index).await;
    let what = "Feature has an invalid query returning empty aggregated data: v";
    assert!(refusal.2.contains(what), "{refusal:?}");
}
