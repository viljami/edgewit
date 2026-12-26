use rstest::rstest;

use super::*;

fn feature(name: &str, language: &str, template: &str, params: &[&str]) -> Value {
    json!({"name": name, "template_language": language, "template": template, "params": params})
}

fn set(features: &[Value]) -> Result<FeatureSet, Refusal> {
    FeatureSet::parse(&json!({"features": features}), Some("s"))
}

fn plain(name: &str, template: &str) -> Value {
    feature(name, "mustache", template, &[])
}

#[test]
fn features_are_added_at_the_end_or_in_the_place_of_the_old_one() {
    let set = set(&[plain("a", "1"), plain("b", "1")]).expect("a set");
    let more = |name: &str| vec![Feature::parse(&plain(name, "2"), None).expect("a feature")];
    let shown = |set: Result<FeatureSet, Refusal>| -> Vec<String> {
        let features = set.expect("a set").features.into_iter();
        features
            .map(|feature| format!("{}{}", feature.name, feature.text()))
            .collect()
    };
    assert_eq!(
        shown(set.clone().with(more("c"), false)),
        ["a1", "b1", "c2"]
    );
    assert_eq!(shown(set.clone().with(more("c"), true)), ["a1", "b1", "c2"]);
    assert_eq!(shown(set.clone().with(more("a"), true)), ["a2", "b1"]);
    assert_eq!(
        set.with(more("a"), false).expect_err("a refusal").reason,
        "Feature [a] defined twice in this set: feature names must be unique in a set."
    );
}

#[test]
fn a_set_has_an_end() {
    let many =
        |count: usize| -> Vec<Value> { (0..count).map(|at| plain(&at.to_string(), "x")).collect() };
    assert!(set(&many(MOST)).is_ok());
    assert_eq!(
        set(&many(MOST + 1)).expect_err("a refusal").reason,
        "The resulting feature set would be too large"
    );
}

#[rstest]
#[case::of_another_and_a_parameter("a * k", &["k"], None)]
#[case::of_nothing_known("a * zz", &["k"], Some("Derived feature [d] refers to unknown feature or parameter: [zz]"))]
#[case::of_a_name_for_two(
    "a", &["a"], Some("Duplicate name a . Cannot be used as both feature name and query parameter name")
)]
fn derived_features_are_made_of_what_is_there(
    #[case] expression: &str,
    #[case] params: &[&str],
    #[case] refused: Option<&str>,
) {
    let derived = feature("d", "derived_expression", expression, params);
    let checked = set(&[plain("a", "x"), derived]).expect("a set").check();
    assert_eq!(
        checked.err().map(|refusal| refusal.reason).as_deref(),
        refused
    );
}
