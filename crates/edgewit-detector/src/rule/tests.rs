use rstest::rstest;

use super::*;

fn features() -> Vec<Feature> {
    let feature = |name: &str, enabled: bool| json!({"feature_name": name, "feature_enabled": enabled, "aggregation_query": {"a": {}}});
    let all = json!([
        feature("a", true),
        feature("off", false),
        feature("b", true)
    ]);
    Feature::all(all.as_array()).expect("features")
}

fn rules(conditions: &Value) -> Result<Vec<Rule>, Refusal> {
    let rules = json!([{"action": "IGNORE_ANOMALY", "conditions": conditions}]);
    Rule::all(rules.as_array(), &features())
}

#[test]
fn each_kind_of_condition_goes_to_its_feature_and_its_side() {
    let condition = |feature: &str, kind: &str, value: f64| json!({"feature_name": feature, "threshold_type": kind, "operator": "LTE", "value": value});
    let rules = rules(&json!([
        condition("b", "ACTUAL_OVER_EXPECTED_MARGIN", 1.0),
        condition("a", "EXPECTED_OVER_ACTUAL_MARGIN", 2.0),
        condition("b", "ACTUAL_OVER_EXPECTED_RATIO", 3.0),
        condition("a", "EXPECTED_OVER_ACTUAL_RATIO", 4.0),
        {"feature_name": "a", "threshold_type": "actual_is_below_expected"},
    ]));
    let rules = rules.expect("rules");
    let features = features();
    let enabled: Vec<&Feature> = features.iter().filter(|feature| feature.enabled).collect();
    let ignored = ignored(&rules, &enabled);
    assert_eq!(
        (ignored.above, ignored.below),
        (vec![0.0, 1.0], vec![2.0, 0.0])
    );
    assert_eq!(
        (ignored.above_ratio, ignored.below_ratio),
        (vec![0.0, 3.0], vec![4.0, 0.0])
    );
    let shown = json!({"feature_name": "a", "threshold_type": "ACTUAL_IS_BELOW_EXPECTED", "operator": null});
    assert_eq!(rules[0].render()["conditions"][4], shown);
}

#[test]
fn without_rules_each_enabled_feature_may_be_off_by_a_fifth() {
    let rules = Rule::all(None, &features()).expect("rules");
    let named: Vec<_> = rules
        .iter()
        .map(|rule| rule.conditions[0].feature.as_str())
        .collect();
    assert_eq!(named, ["a", "b"]);
}

#[rstest]
#[case::an_unknown_feature(json!([{"feature_name": "zz", "threshold_type": "ACTUAL_IS_OVER_EXPECTED"}]), "Feature \"zz\" specified in a suppression rule does not exist.")]
#[case::a_feature_that_is_off(json!([{"feature_name": "off", "threshold_type": "ACTUAL_IS_OVER_EXPECTED"}]), "Feature \"off\" specified in a suppression rule is not enabled.")]
#[case::no_feature(json!([{"threshold_type": "ACTUAL_IS_OVER_EXPECTED"}]), "A condition is missing the feature name.")]
#[case::no_value(json!([{"feature_name": "a", "threshold_type": "ACTUAL_OVER_EXPECTED_RATIO", "operator": "LTE"}]), "The threshold value for feature \"a\" is not a valid number.")]
#[case::a_value_of_zero(json!([{"feature_name": "a", "threshold_type": "ACTUAL_OVER_EXPECTED_RATIO", "operator": "LTE", "value": 0}]), "The threshold value for feature \"a\" must be a positive number.")]
#[case::a_value_too_many(json!([{"feature_name": "a", "threshold_type": "ACTUAL_IS_OVER_EXPECTED", "value": 1}]), "For threshold type \"ACTUAL_IS_OVER_EXPECTED\", both operator and value must be empty or null, as this rule compares actual to expected values directly")]
#[case::an_operator_too_many(json!([{"feature_name": "a", "threshold_type": "ACTUAL_IS_OVER_EXPECTED", "operator": "LTE"}]), "For threshold type \"ACTUAL_IS_OVER_EXPECTED\", both operator and value must be empty or null, as this rule compares actual to expected values directly")]
#[case::no_conditions(json!(null), "A suppression rule or its conditions are not properly defined.")]
fn a_rule_that_cannot_be_is_refused(#[case] conditions: Value, #[case] reason: &str) {
    let refusal = rules(&conditions).expect_err("a refusal");
    assert_eq!(refusal.reason, format!("Suppression Rule Error: {reason}"));
    assert_eq!(refusal.issue, Some("rules"));
}

#[rstest]
#[case::a_kind(json!([{"feature_name": "a", "threshold_type": "x"}]), "ThresholdType.X")]
#[case::an_operator(json!([{"feature_name": "a", "threshold_type": "x", "operator": "gte"}]), "Operator.GTE")]
fn an_unknown_word_is_refused_as_opensearch_does(#[case] conditions: Value, #[case] word: &str) {
    let refusal = rules(&conditions).expect_err("a refusal");
    let reason = format!("No enum constant org.opensearch.ad.model.{word}");
    assert_eq!((refusal.reason, refusal.issue), (reason, None));
}

#[test]
fn another_action_and_rules_without_features_are_refused() {
    let nope = json!([{"action": "nope"}]);
    let refusal = Rule::all(nope.as_array(), &features()).expect_err("a refusal");
    assert_eq!(
        refusal.reason,
        "No enum constant org.opensearch.ad.model.Action.NOPE"
    );
    let rule = json!([{"action": "IGNORE_ANOMALY", "conditions": []}]);
    let refusal = Rule::all(rule.as_array(), &[]).expect_err("a refusal");
    let reason =
        "Suppression Rule Error: Features are not defined while suppression rules are provided.";
    assert_eq!(refusal.reason, reason);
}
