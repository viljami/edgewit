use std::collections::HashSet;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Variant, all, check};

#[test]
fn every_variant_is_tried_once() {
    let texts: HashSet<String> = all().iter().map(Variant::text).collect();
    assert_eq!((all().len(), texts.len()), (82, 82));
    for text in [
        "combination=rrf, rank_constant=60",
        "combination=arithmetic_mean, normalization=min_max, weights=0;1",
        "combination=harmonic_mean, normalization=l2, weights=0.3;0.7",
        "combination=arithmetic_mean, normalization=z_score, weights=1;0",
    ] {
        assert!(texts.contains(text), "{text}");
    }
}

#[test]
fn the_pipeline_of_a_variant() {
    let ranks = Variant::Ranks { constant: 5 };
    assert_eq!(
        ranks.parameters(),
        json!({"combination": "rrf", "rank_constant": 5})
    );
    let pipeline = json!({"phase_results_processors": [
        {"score-ranker-processor": {"combination": {"technique": "rrf", "rank_constant": 5}}}
    ]});
    assert_eq!(ranks.pipeline(), pipeline);

    let scores = Variant::Scores {
        normalization: "l2",
        combination: "harmonic_mean",
        first: 8,
    };
    let parameters =
        json!({"normalization": "l2", "combination": "harmonic_mean", "weights": [0.8, 0.2]});
    assert_eq!(scores.parameters(), parameters);
    let pipeline = json!({"phase_results_processors": [{"normalization-processor": {
        "normalization": {"technique": "l2"},
        "combination": {"technique": "harmonic_mean", "parameters": {"weights": [0.8, 0.2]}},
    }}]});
    assert_eq!(scores.pipeline(), pipeline);
}

#[rstest]
#[case::hybrid(json!({"query": {"hybrid": {"queries": [{}, {}]}}, "search_pipeline": {}}), None)]
#[case::no_query(json!({}), Some("search configuration must have at least one query"))]
#[case::other_query(
    json!({"query": {"match_all": {}}}),
    Some("query in search configuration must be of type hybrid")
)]
#[case::no_queries(
    json!({"query": {"hybrid": {}}}),
    Some("hybrid query in search configuration does not have sub-queries")
)]
#[case::one_query(
    json!({"query": {"hybrid": {"queries": [{}]}}}),
    Some("invalid hybrid query: expected exactly [2] sub-queries but found [1]")
)]
#[case::own_pipeline(
    json!({"query": {"hybrid": {"queries": [{}, {}]}}, "search_pipeline": {"a": 1}}),
    Some("search pipeline is not allowed in search request")
)]
fn what_the_optimizer_takes(#[case] body: Value, #[case] why: Option<&str>) {
    assert_eq!(check(&body).err().as_deref(), why);
}
