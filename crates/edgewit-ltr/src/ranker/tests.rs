//! The scores that models of each kind give, worked out from the definitions of `XGBoost` and `RankLib`.

use rstest::rstest;
use serde_json::json;

use super::*;

/// A ranker over the features `a` and `b`.
fn parse(kind: &str, definition: &Value) -> Result<Ranker, Refusal> {
    let feature = |name: &str| json!({"name": name, "template": "x"});
    let set = json!({"name": "s", "features": [feature("a"), feature("b")]});
    let set = FeatureSet::parse(&set, None).expect("a set");
    let body = json!({"type": kind, "definition": definition});
    Ranker::parse(&set, &Definition::parse(&body).expect("a definition"))
}

fn score(ranker: &Ranker, features: [f32; 2]) -> f32 {
    ranker.score(&mut features.clone())
}

fn assert_near(found: f32, expected: f32) {
    assert!((found - expected).abs() < 1e-6, "{found} is not {expected}");
}

/// A split at 0.5 of `a`, where what is missing goes to `missing`, and the leaf 10.
fn trees(missing: Option<u32>) -> Value {
    let mut split = json!({
        "nodeid": 0, "depth": 0, "split": "a", "split_condition": 0.5, "yes": 1, "no": 2,
        "children": [{"nodeid": 1, "leaf": 1.0}, {"nodeid": 2, "leaf": 2.0}]
    });
    if let Some(missing) = missing {
        split["missing"] = json!(missing);
    }
    json!([split, {"nodeid": 0, "leaf": 10.0}])
}

#[test]
fn a_linear_model_adds_the_scores_times_their_weights() {
    let ranker = parse("model/linear", &json!({"a": 1.5, "b": -2})).expect("a model");
    assert_near(score(&ranker, [2.0, 0.25]), 2.5);
    assert_eq!((ranker.name(), ranker.missing().to_bits()), ("linear", 0));
    assert_near(score(&Ranker::sum(2), [2.0, 0.25]), 2.25);
}

#[test]
fn features_are_brought_to_their_scale_first() {
    let set = json!({"name": "s", "features": [{"name": "a", "template": "x"}, {"name": "b", "template": "x"}]});
    let set = FeatureSet::parse(&set, None).expect("a set");
    let body = json!({
        "type": "model/linear", "definition": {"a": 1, "b": 1},
        "feature_normalizers": {"b": {"standard": {"mean": 1, "standard_deviation": 2}}}
    });
    let ranker = Ranker::parse(&set, &Definition::parse(&body).expect("a definition"));
    assert_near(score(&ranker.expect("a model"), [1.0, 5.0]), 3.0);
}

#[rstest]
#[case::below(Some(1), 0.25, 11.0)]
#[case::at_the_threshold(Some(1), 0.5, 12.0)]
#[case::above(Some(1), 0.75, 12.0)]
#[case::missing_to_the_left(Some(1), f32::NAN, 11.0)]
#[case::missing_to_the_right(Some(2), f32::NAN, 12.0)]
#[case::missing_without_a_side(None, f32::NAN, 12.0)]
fn a_dumped_tree_of_xgboost_goes_left_below_the_threshold(
    #[case] missing: Option<u32>,
    #[case] a: f32,
    #[case] expected: f32,
) {
    let ranker = parse("model/xgboost+json", &trees(missing)).expect("a model");
    assert_near(score(&ranker, [a, 0.0]), expected);
    assert_eq!(ranker.name(), "naive_additive_decision_tree");
    assert!(ranker.missing().is_nan());
    let text = Value::String(trees(missing).to_string());
    assert_eq!(parse("model/xgboost+json", &text), Ok(ranker));
}

#[rstest]
#[case("reg:logistic", 0.999_983_3)]
#[case("binary:logistic", 0.999_983_3)]
#[case("rank:ndcg", 11.0)]
#[case("rank:map", 11.0)]
#[case("rank:pairwise", 11.0)]
#[case("reg:linear", 11.0)]
#[case("binary:logitraw", 11.0)]
fn the_objective_of_xgboost_says_how_the_sum_is_shown(
    #[case] objective: &str,
    #[case] expected: f32,
) {
    let definition =
        json!({"objective": objective, "splits": trees(None), "missing_as_zero": true});
    let ranker = parse("model/xgboost+json", &definition).expect("a model");
    assert_near(score(&ranker, [0.0, 0.0]), expected);
    assert_near(ranker.missing(), 0.0);
}

/// A model that `XGBoost` saved, whose first feature is `b`, with `changes` of its tree.
fn saved(changes: &Value) -> Value {
    let mut tree = json!({
        "left_children": [1, -1, -1], "right_children": [2, -1, -1],
        "split_indices": [0, 0, 0], "split_conditions": [0.5, 0.0, 0.0],
        "base_weights": [0.0, 3.0, 4.0], "default_left": [1, 0, 0]
    });
    for (name, value) in changes.as_object().expect("changes") {
        tree[name] = value.clone();
    }
    let mut other = tree.clone();
    other["base_weights"] = json!([0.0, 10.0, 20.0]);
    json!({"learner": {
        "feature_names": ["b", "a"], "feature_types": ["float", "float"],
        "objective": {"name": "rank:pairwise"},
        "gradient_booster": {"model": {"trees": [tree, other]}}
    }})
}

#[rstest]
#[case::below(0.25, 13.0)]
#[case::at_the_threshold(0.5, 24.0)]
#[case::missing(f32::NAN, 13.0)]
fn a_saved_model_of_xgboost_names_features_by_their_places(#[case] b: f32, #[case] expected: f32) {
    let ranker = parse("model/xgboost+json+raw", &saved(&json!({}))).expect("a model");
    assert_near(score(&ranker, [9.0, b]), expected);
    let right = saved(&json!({"default_left": [0, 0, 0]}));
    let ranker = parse("model/xgboost+json+raw", &right).expect("a model");
    assert_near(score(&ranker, [9.0, f32::NAN]), 24.0);
}

#[rstest]
#[case::the_other_way_round(json!({"left_children": [2, -1, -1], "right_children": [1, -1, -1]}), 24.0)]
#[case::without_a_left_child(json!({"left_children": [-1, -1, -1]}), 0.0)]
#[case::without_a_right_child(json!({"right_children": [-1, -1, -1]}), 0.0)]
fn a_saved_node_is_a_leaf_unless_it_has_both_children(
    #[case] changes: Value,
    #[case] expected: f32,
) {
    let ranker = parse("model/xgboost+json+raw", &saved(&changes)).expect("a model");
    assert_near(score(&ranker, [9.0, 0.25]), expected);
}

#[rstest]
#[case::a_child_that_is_not_there(json!({"left_children": [3, -1, -1]}), "Child node reference ID [3] is invalid")]
#[case::a_way_back(json!({"left_children": [0, -1, -1]}), "Child node reference ID [0] is invalid")]
#[case::two_ways_to_one(json!({"left_children": [2, -1, -1]}), "Child node reference ID [2] is invalid")]
#[case::no_nodes(json!({"left_children": []}), "Child node reference ID [0] is invalid")]
#[case::a_short_list(json!({"base_weights": [0.0]}), "[xgboost_tree] [base_weights] is missing or too short")]
#[case::an_unknown_place(json!({"split_indices": [2, 0, 0]}), "[xgboost_tree] [split_indices] is missing or too short")]
fn a_saved_tree_that_is_broken_is_refused(#[case] changes: Value, #[case] reason: &str) {
    let refusal = parse("model/xgboost+json+raw", &saved(&changes)).expect_err("a refusal");
    assert_eq!(refusal.reason, reason);
}

const ENSEMBLE: &str = r#"<ensemble>
<tree id="1" weight="0.5">
<split><feature> 1 </feature><threshold> 0.5 </threshold>
<split pos="left"><output> -2.0 </output></split>
<split pos="right"><output> 4.0 </output></split>
</split></tree>
<tree id="2" weight="1"><split><output> 1.0 </output></split></tree>
</ensemble>"#;

#[rstest]
#[case::trees_go_left_at_the_threshold(format!("## LambdaMART\n## a note\n\n{ENSEMBLE}"), "LambdaMART", [0.5, 0.0], 0.0)]
#[case::trees_go_right_above_it(format!("## MART\n{ENSEMBLE}"), "MART", [0.75, 0.0], 3.0)]
#[case::a_forest_has_the_mean(format!("## Random Forests\n{ENSEMBLE}\n{ENSEMBLE}"), "Random Forests", [0.75, 0.0], 3.0)]
#[case::missing_counts_as_nothing(format!("## MART\n{ENSEMBLE}"), "MART", [f32::NAN, 0.0], 0.0)]
#[case::weights("## Coordinate Ascent\n1:0.5 2:2 # it".to_owned(), "Coordinate Ascent", [2.0, 3.0], 7.0)]
#[case::weights_of_ada("## AdaRank\n1:0.5".to_owned(), "AdaRank", [2.0, 3.0], 1.0)]
#[case::weights_and_a_constant("## Linear Regression\n0:0.25 1:0.5 2:2".to_owned(), "Linear Regression", [2.0, 3.0], 7.25)]
#[case::weights_over_a_threshold("## RankBoost\n1:2:0.5 2:2.5:4 2:2.75:8".to_owned(), "RankBoost", [2.0, 3.0], 12.0)]
// One hidden neuron: 1 / (1 + e^-(0.5a + 1b + 0.25)), then the same of 2x - 1.
#[case::a_network("## RankNet\n1 2\n1\n1\n0 0 0.5\n0 1 1\n0 2 0.25 -0.5\n1 0 2".to_owned(), "RankNet", [1.0, 0.25], 0.723_545_5)]
fn models_of_ranklib_score_as_it_does(
    #[case] text: String,
    #[case] name: &str,
    #[case] features: [f32; 2],
    #[case] expected: f32,
) {
    let ranker = parse("model/ranklib", &Value::String(text)).expect("a model");
    assert_eq!(ranker.name(), name);
    assert_near(score(&ranker, features), expected);
}

#[rstest]
#[case::no_algorithm("zz", "[zz] is no algorithm of RankLib")]
#[case::a_feature_too_many(
    "## AdaRank\n3:1",
    "it uses the feature 3, but the set has 2, which count from 1"
)]
#[case::the_feature_zero(
    "## AdaRank\n0:1",
    "it uses the feature 0, but the set has 2, which count from 1"
)]
#[case::no_weights("## AdaRank\n# none", "it has no weights")]
#[case::a_weight_that_is_none("## AdaRank\n1", "[1] is not a feature with a weight")]
#[case::no_threshold(
    "## RankBoost\n1:2",
    "[1:2] is not a feature with a threshold and a weight"
)]
#[case::no_trees("## MART\n", "it has no <ensemble>")]
#[case::an_empty_ensemble("## MART\n<ensemble></ensemble>", "an <ensemble> has no <tree>")]
#[case::two_ensembles(
    "## MART\n<ensemble><tree weight=\"1\"><split><output>1</output></split></tree></ensemble><ensemble><tree weight=\"1\"><split><output>1</output></split></tree></ensemble>",
    "it needs one <ensemble>"
)]
#[case::no_network("## ListNet\n1 2\n1", "the network is not complete")]
#[case::a_large_network("## ListNet\n1 2\n1\n1000000", "the network is too large")]
#[case::another_layer(
    "## ListNet\n1 2\n0\n1 0 2",
    "[1 0 2] is about a neuron that is not there"
)]
#[case::another_neuron(
    "## ListNet\n1 2\n0\n0 3 2",
    "[0 3 2] is about a neuron that is not there"
)]
#[case::too_few_numbers("## ListNet\n1 2\n0\n0 0", "[0 0] has not enough numbers")]
fn what_ranklib_would_not_write_is_refused(#[case] text: &str, #[case] reason: &str) {
    let refusal = parse("model/ranklib", &json!(text)).expect_err("a refusal");
    assert_eq!(
        (refusal.kind, refusal.reason),
        (
            "rank_lib_error",
            format!("Error in model loading: {reason}")
        )
    );
}

#[rstest]
#[case::to_the_left(true)]
#[case::to_the_right(false)]
fn how_deep_a_tree_of_ranklib_is_has_an_end(#[case] to_the_left: bool) {
    let deep = |depth: usize| {
        let split = "<split><feature>1</feature><threshold>0</threshold>";
        let leaf = "<split><output>1</output></split>";
        let (open, close) = if to_the_left {
            (split.to_owned(), format!("{leaf}</split>"))
        } else {
            (format!("{split}{leaf}"), "</split>".to_owned())
        };
        let (open, close) = (open.repeat(depth), close.repeat(depth));
        format!("## MART\n<ensemble><tree weight=\"1\">{open}{leaf}{close}</tree></ensemble>")
    };
    assert!(Ranker::ranklib(&deep(400), 1).is_ok());
    let refusal = Ranker::ranklib(&deep(600), 1).expect_err("a refusal");
    assert_eq!(refusal.reason, "Error in model loading: a tree is too deep");
}

#[rstest]
#[case::an_unknown_feature("model/linear", json!({"zz": 1}), "Feature [zz] is unknown.")]
#[case::a_weight_that_is_a_text("model/linear", json!({"a": "1"}), "Expected a float for [a]")]
#[case::a_list_of_weights("model/linear", json!([1]), "Expected start object")]
#[case::no_trees("model/xgboost+json", json!([]), "XGBoost model must define at lease one tree")]
#[case::no_splits("model/xgboost+json", json!({}), "XGBoost model missing required field [splits]")]
#[case::another_objective(
    "model/xgboost+json", json!({"objective": "zz", "splits": []}), "Objective [zz] is not a valid XGBoost objective"
)]
#[case::a_leaf_without_an_id(
    "model/xgboost+json", json!([{"leaf": 1}]), "This leaf does not have all the required fields"
)]
#[case::a_split_without_children(
    "model/xgboost+json", json!([{"nodeid": 0}]), "This split does not have all the required fields"
)]
#[case::another_text("model/ranklib", json!({}), "A model of RankLib is a text")]
#[case::another_type("zz", json!({}), "Unsupported LtrRanker format/type [zz]")]
fn definitions_that_cannot_rank_are_refused(
    #[case] kind: &str,
    #[case] definition: Value,
    #[case] reason: &str,
) {
    assert_eq!(
        parse(kind, &definition).expect_err("a refusal").reason,
        reason
    );
}

#[rstest]
#[case::the_wrong_side("yes", 2)]
#[case::the_other_wrong_side("no", 1)]
#[case::missing_to_nowhere("missing", 3)]
fn a_split_goes_to_its_children(#[case] name: &str, #[case] to: u32) {
    let mut trees = trees(None);
    trees[0][name] = json!(to);
    let refusal = parse("model/xgboost+json", &trees).expect_err("a refusal");
    assert!(refusal.reason.starts_with("Split structure is invalid"));
}

#[test]
fn a_text_that_is_no_json_is_refused_with_what_the_parser_says() {
    let refusal = parse("model/linear", &json!("{")).expect_err("a refusal");
    assert_eq!(refusal.reason, "Cannot parse model");
    let cause = refusal.cause.expect("a cause");
    assert_eq!(cause.kind, "json_parse_exception");
}
