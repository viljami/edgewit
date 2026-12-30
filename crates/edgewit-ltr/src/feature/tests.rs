use rstest::rstest;

use super::*;

#[test]
fn a_feature_is_a_template_in_mustache_when_it_does_not_say() {
    let feature = Feature::parse(&json!({"template": {"match_all": {}}}), Some("f"));
    let feature = feature.expect("a feature");
    assert_eq!(
        feature.render(),
        json!({"name": "f", "params": [], "template_language": "mustache", "template": {"match_all": {}}})
    );
    assert_eq!(feature.text(), r#"{"match_all":{}}"#);
    assert_eq!(feature.expression(), Ok(None));
}

#[rstest]
#[case::no_name(json!({"template": "x"}), None, "Field [name] is mandatory")]
#[case::another_name(json!({"name": "u", "template": "x"}), Some("f"), "Invalid [name], expected [f] but got [u]")]
#[case::a_template_that_is_a_number(
    json!({"template": 3}), Some("f"), "[feature] template doesn't support values of type: VALUE_NUMBER"
)]
fn what_is_no_feature_is_refused(
    #[case] body: Value,
    #[case] name: Option<&str>,
    #[case] reason: &str,
) {
    assert_eq!(
        Feature::parse(&body, name).expect_err("a refusal").reason,
        reason
    );
}

#[test]
fn a_language_that_edgewit_does_not_have_is_refused() {
    let body = json!({"name": "f", "template": "x", "template_language": "zz"});
    let feature = Feature::parse(&body, None).expect("a feature");
    assert_eq!(
        feature.expression().expect_err("a refusal").reason,
        "Feature [f] has the template language [zz]: Edgewit knows [mustache], [derived_expression] and [script_feature]"
    );
}

#[test]
fn a_script_is_no_expression() {
    let body =
        json!({"name": "f", "template": {"source": "1.0"}, "template_language": "script_feature"});
    let feature = Feature::parse(&body, None).expect("a feature");
    assert_eq!(feature.expression(), Ok(None));
}

#[test]
fn every_parameter_has_to_be_there() {
    let body = json!({"name": "f", "template": "x", "params": ["a", "b", "c"]});
    let feature = Feature::parse(&body, None).expect("a feature");
    assert_eq!(
        feature.check_params(&json!({"a": 1, "b": null, "c": 0, "d": 1})),
        Ok(())
    );
    let refusal = feature.check_params(&json!({"b": 1}));
    assert_eq!(
        refusal.expect_err("a refusal").reason,
        "Missing required param(s): [a,c]"
    );
}
