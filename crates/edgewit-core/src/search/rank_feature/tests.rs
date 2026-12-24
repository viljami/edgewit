use rstest::rstest;
use serde_json::{Value, json};

use super::{Function, RankFeature, describe, parse};
use crate::{json_tree, mapping::Mappings, search::query::Query};

const MEAN: Function = Function::Saturation { pivot: None };

fn sigmoid(pivot: f32, exponent: f32) -> Function {
    Function::Sigmoid { pivot, exponent }
}

fn log(scaling_factor: f32) -> Function {
    Function::Log { scaling_factor }
}

fn saturation(pivot: f32) -> Function {
    Function::Saturation { pivot: Some(pivot) }
}

#[rstest]
#[case::log(log(2.0), 2.0 * 5.0_f32.ln())]
#[case::saturation(saturation(1.0), 1.5)]
#[case::at_the_pivot(saturation(3.0), 1.0)]
#[case::sigmoid(sigmoid(1.0, 2.0), 1.8)]
#[case::linear(Function::Linear, 6.0)]
fn a_function_scores_the_number_3(#[case] function: Function, #[case] expected: f32) {
    let score = function.score(3.0, 2.0);
    assert!((score - expected).abs() < 1e-6, "{score}");
}

#[rstest]
#[case::log(log(1.0), true)]
#[case::log_below_1(log(0.99), false)]
#[case::log_infinite(log(f32::INFINITY), false)]
#[case::pivot(saturation(0.1), true)]
#[case::pivot_0(saturation(0.0), false)]
#[case::pivot_infinite(saturation(f32::INFINITY), false)]
#[case::mean(MEAN, true)]
#[case::sigmoid(sigmoid(1.0, 1.0), true)]
#[case::sigmoid_pivot_0(sigmoid(0.0, 1.0), false)]
#[case::sigmoid_exponent_0(sigmoid(1.0, 0.0), false)]
#[case::linear(Function::Linear, true)]
fn a_function_has_a_score_for_every_number(#[case] function: Function, #[case] is_defined: bool) {
    assert_eq!(function.check(false).is_ok(), is_defined);
}

/// The logarithm of an inverse is below 0.
#[test]
fn only_a_logarithm_needs_more_to_be_better() {
    assert!(log(2.0).check(true).is_err());
    for function in [MEAN, saturation(1.0), sigmoid(1.0, 1.0), Function::Linear] {
        assert!(function.check(true).is_ok());
    }
}

fn ranked(field: &str, function: Function) -> RankFeature {
    RankFeature {
        field: field.to_owned(),
        function,
        boost: 1.0,
    }
}

#[test]
fn only_the_default_pivot_is_a_mean() {
    assert!(ranked("f", MEAN).has_mean());
    assert!(!ranked("f", saturation(1.0)).has_mean());
    assert!(!ranked("f", Function::Linear).has_mean());
}

#[rstest]
#[case::mean(
    "o.f",
    MEAN,
    "_feature, feature=o.f, function=SaturationFunction(pivot=null)"
)]
#[case::pivot(
    "o.f",
    saturation(2.0),
    "_feature, feature=o.f, function=SaturationFunction(pivot=2.0)"
)]
#[case::alias(
    "al",
    Function::Linear,
    "_feature, feature=o.f, function=LinearFunction"
)]
#[case::log(
    "s.a",
    log(2.0),
    "s, feature=a, function=LogFunction(scalingFactor=2.0)"
)]
#[case::sigmoid(
    "s.a",
    sigmoid(7.0, 0.5),
    "s, feature=a, function=SigmoidFunction(pivot=7.0, a=0.5)"
)]
fn a_query_is_shown_as_lucene_does(
    #[case] field: &str,
    #[case] function: Function,
    #[case] expected: &str,
) {
    let shown = describe(&mappings(), &ranked(field, function));
    assert_eq!(shown, format!("FeatureQuery(field={expected})"));
}

#[rstest]
fn a_field_that_is_not_there_finds_nothing(#[values("zz", "o", "o.zz")] field: &str) {
    let shown = describe(&mappings(), &ranked(field, MEAN));
    assert_eq!(shown, "MatchNoDocsQuery(\"\")");
}

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "o": {"properties": {"f": {"type": "rank_feature"}}},
        "s": {"type": "rank_features"},
        "al": {"type": "alias", "path": "o.f"},
    }}))
    .unwrap()
}

fn parsed(body: &Value) -> Query {
    parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap()
}

#[rstest]
#[case::unsaid(json!({}), MEAN)]
#[case::saturation(json!({"saturation": {}}), MEAN)]
#[case::pivot(json!({"saturation": {"pivot": 2}}), saturation(2.0))]
#[case::log(json!({"log": {"scaling_factor": "3"}}), log(3.0))]
#[case::sigmoid(json!({"sigmoid": {"exponent": 2, "pivot": 1}}), sigmoid(1.0, 2.0))]
#[case::linear(json!({"linear": {}}), Function::Linear)]
fn a_function_is_read(#[case] mut body: Value, #[case] function: Function) {
    body["field"] = "f".into();
    assert_eq!(parsed(&body), Query::RankFeature(ranked("f", function)));
}

#[test]
fn a_boost_is_read() {
    let mut expected = ranked("f", MEAN);
    expected.boost = 2.5;
    let read = parsed(&json!({"field": "f", "boost": 2.5, "_name": "n"}));
    assert_eq!(read, Query::RankFeature(expected));
}
