use rstest::rstest;
use serde_json::json;

use super::*;
use crate::names::{EVENTS, INFO};

type Of = fn(&str, &Map<String, Value>) -> Vec<Usage>;

fn events(found: Vec<Usage>) -> Vec<&'static str> {
    found.into_iter().map(|usage| usage.event).collect()
}

#[rstest]
#[case::embedding("text_embedding", json!({}), &["text_embedding"])]
#[case::image("text_image_embedding", json!({}), &["text_image_embedding"])]
#[case::sparse("sparse_encoding", json!({"skip_existing": false}), &["sparse_encoding"])]
#[case::skipping("sparse_encoding", json!({"skip_existing": true}), &["sparse_encoding", "skip_existing"])]
#[case::tokens("text_chunking", json!({"algorithm": {"fixed_token_length": {}}}), &["text_chunking", "text_chunking_fixed_token_length"])]
#[case::no_algorithm("text_chunking", json!({"algorithm": {}}), &["text_chunking", "text_chunking_fixed_token_length"])]
#[case::characters("text_chunking", json!({"algorithm": {"fixed_char_length": {}}}), &["text_chunking", "text_chunking_fixed_char_length"])]
#[case::delimiter("text_chunking", json!({"algorithm": {"delimiter": {}}}), &["text_chunking", "text_chunking_delimiter"])]
#[case::another("set", json!({"skip_existing": true}), &[])]
fn ingest_processors_are_counted_by_what_they_do(
    #[case] kind: &str,
    #[case] config: Value,
    #[case] expected: &[&str],
) {
    let found = events(ingest(kind, config.as_object().expect("an object")));
    let expected: Vec<String> = expected
        .iter()
        .map(|name| format!("processors.ingest.{name}_executions"))
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
#[case::translator("agentic_query_translator", json!({}), &["agentic.agentic_query_translator"])]
#[case::context("agentic_context", json!({}), &["agentic.agentic_context"])]
#[case::enricher("neural_query_enricher", json!({}), &["neural_query_enricher"])]
#[case::two_phase("neural_sparse_two_phase_processor", json!({}), &["neural_sparse_two_phase"])]
#[case::model("rerank", json!({"ml_opensearch": {}}), &["rerank_ml"])]
#[case::field("rerank", json!({"by_field": {}}), &["rerank_by_field"])]
#[case::other_rerank("rerank", json!({}), &[])]
#[case::defaults("normalization-processor", json!({}), &["hybrid.normalization_processor", "hybrid.norm_minmax", "hybrid.comb_arithmetic"])]
#[case::l2("normalization-processor", json!({"normalization": {"technique": "l2"}, "combination": {"technique": "geometric_mean"}}), &["hybrid.normalization_processor", "hybrid.norm_l2", "hybrid.comb_geometric"])]
#[case::z_score("normalization-processor", json!({"normalization": {"technique": "z_score"}, "combination": {"technique": "harmonic_mean"}}), &["hybrid.normalization_processor", "hybrid.norm_zscore", "hybrid.comb_harmonic"])]
#[case::unknown("normalization-processor", json!({"normalization": {"technique": "x"}, "combination": {"technique": "x"}}), &["hybrid.normalization_processor"])]
#[case::ranks("score-ranker-processor", json!({"combination": {"technique": "rrf"}}), &["hybrid.rank_based_normalization_processor", "hybrid.comb_rrf"])]
#[case::another("oversample", json!({}), &[])]
fn search_processors_are_counted_by_what_they_do(
    #[case] kind: &str,
    #[case] config: Value,
    #[case] expected: &[&str],
) {
    let found = events(search(kind, config.as_object().expect("an object")));
    let expected: Vec<String> = expected
        .iter()
        .map(|name| format!("processors.search.{name}_executions"))
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
#[case::plain(json!({"hybrid": {"queries": [{"match_all": {}}]}}), &["hybrid_query"])]
#[case::filter(json!({"hybrid": {"queries": [], "filter": {}}}), &["hybrid_query", "hybrid_query_with_filter"])]
#[case::pages(json!({"hybrid": {"queries": [], "pagination_depth": 5}}), &["hybrid_query", "hybrid_query_with_pagination"])]
#[case::inner(json!({"hybrid": {"queries": [{"bool": {"must": [{"nested": {"inner_hits": {}}}]}}]}}), &["hybrid_query", "hybrid_query_with_inner_hits"])]
#[case::another(json!({"match_all": {}}), &[])]
fn a_hybrid_query_is_counted_by_its_options(#[case] query: Value, #[case] expected: &[&str]) {
    let expected: Vec<String> = expected
        .iter()
        .map(|name| format!("query.hybrid.{name}_requests"))
        .collect();
    assert_eq!(events(whole(&query)), expected);
}

#[test]
fn a_question_is_counted_and_no_other_query() {
    let asked = json!({"agentic": {"query_text": "x"}});
    assert_eq!(
        events(whole(&asked)),
        ["query.agentic.agentic_query_requests"]
    );
    assert_eq!(events(whole(&json!({"match": {"agentic": "x"}}))), [""; 0]);
}

/// What is counted under a name that nobody shows would be lost.
#[test]
fn every_name_is_one_that_is_shown() {
    let config = |value: Value| value.as_object().cloned().unwrap_or_default();
    let mut all = vec![NEURAL, NEURAL_VECTOR, NEURAL_SPARSE];
    let skipping = config(json!({"skip_existing": true}));
    for kind in ["text_embedding", "text_image_embedding", "sparse_encoding"] {
        all.extend(ingest(kind, &skipping));
    }
    for algorithm in ["delimiter", "fixed_char_length", "fixed_token_length"] {
        let config = config(json!({"algorithm": {algorithm: {}}}));
        all.extend(ingest("text_chunking", &config));
    }
    for kind in [
        "agentic_query_translator",
        "agentic_context",
        "neural_query_enricher",
        "neural_sparse_two_phase_processor",
        "score-ranker-processor",
    ] {
        all.extend(search(kind, &Map::new()));
    }
    for way in ["ml_opensearch", "by_field"] {
        all.extend(search("rerank", &config(json!({way: {}}))));
    }
    for norm in ["l2", "min_max", "z_score"] {
        for mean in ["arithmetic_mean", "geometric_mean", "harmonic_mean"] {
            let config = config(
                json!({"normalization": {"technique": norm}, "combination": {"technique": mean}}),
            );
            all.extend(search("normalization-processor", &config));
        }
    }
    all.extend(whole(
        &json!({"hybrid": {"filter": 1, "pagination_depth": 1, "queries": {"inner_hits": 1}}}),
    ));
    all.extend(whole(&json!({"agentic": {}})));
    for usage in all {
        assert!(EVENTS.contains(&usage.event), "{usage:?}");
        assert!(
            usage.info.is_none_or(|info| INFO.contains(&info)),
            "{usage:?}"
        );
    }
}

#[rstest]
#[case::one_list(&["processors"], ingest, 2)]
#[case::other_list(&["request_processors", "response_processors"], search, 0)]
fn pipelines_are_counted_by_their_processors(
    #[case] lists: &[&str],
    #[case] of: Of,
    #[case] expected: u64,
) {
    let pipelines = [
        json!({"processors": [{"text_embedding": {}}, {"set": {}}]}),
        json!({"processors": [{"text_embedding": null}], "on_failure": [{"text_embedding": {}}]}),
        json!({"processors": 1}),
    ];
    let counts = configured(pipelines.iter(), lists, of);
    let name = "processors.ingest.text_embedding_processors_in_pipelines";
    assert_eq!(counts.get(name).copied().unwrap_or_default(), expected);
}
