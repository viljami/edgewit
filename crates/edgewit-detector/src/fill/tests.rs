use rstest::rstest;

use super::*;

fn features() -> Vec<Feature> {
    let all = json!([
        {"feature_name": "a", "aggregation_query": {"a": {}}},
        {"feature_name": "b", "aggregation_query": {"a": {}}}
    ]);
    Feature::all(all.as_array()).expect("features")
}

#[rstest]
#[case::zero(json!({"method": "zero"}), json!({"method": "ZERO"}), Fill::Values(vec![0.0, 0.0]))]
#[case::the_one_before(json!({"method": "PREVIOUS"}), json!({"method": "PREVIOUS"}), Fill::Previous)]
#[case::fixed(
    json!({"method": "FIXED_VALUES", "default_fill": [{"feature_name": "b", "data": 2}, {"feature_name": "a", "data": 1.5}]}),
    json!({"method": "FIXED_VALUES", "default_fill": [{"feature_name": "b", "data": 2.0}, {"feature_name": "a", "data": 1.5}]}),
    Fill::Values(vec![1.5, 2.0])
)]
fn missing_values_are_filled_as_the_method_says(
    #[case] option: Value,
    #[case] shown: Value,
    #[case] fill: Fill,
) {
    let features = features();
    let features: Vec<&Feature> = features.iter().collect();
    let imputation = Imputation::parse(&option).expect("an imputation");
    assert_eq!(imputation.check(&features), Ok(()));
    assert_eq!(
        (imputation.render(), imputation.fill(&features)),
        (shown, fill)
    );
}

#[rstest]
#[case::none(json!([]), "Enabled features are present, but no default fill values are provided.")]
#[case::too_few(json!([{"feature_name": "a", "data": 1}]), "Mismatch between the number of enabled features and default fill values. Number of default fill values: 1. Number of enabled features: 2.")]
#[case::another(json!([{"feature_name": "a", "data": 1}, {"feature_name": "c", "data": 1}]), "Missing feature name: b.")]
fn fixed_values_have_to_be_those_of_the_features(#[case] values: Value, #[case] reason: &str) {
    let features = features();
    let features: Vec<&Feature> = features.iter().collect();
    let option = json!({"method": "FIXED_VALUES", "default_fill": values});
    let refusal = Imputation::parse(&option)
        .expect("an imputation")
        .check(&features);
    assert_eq!(refusal, Err(Refusal::issue("imputation_option", reason)));
}

#[test]
fn an_unknown_method_is_refused() {
    let refusal = Imputation::parse(&json!({"method": "nope"})).expect_err("a refusal");
    let reason = "No enum constant org.opensearch.timeseries.dataprocessor.ImputationMethod.NOPE";
    assert_eq!(refusal, Refusal::bad(reason));
}
