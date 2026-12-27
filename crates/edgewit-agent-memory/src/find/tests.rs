use rstest::rstest;
use serde_json::{Value, json};

use super::{Ask, like_facts};
use crate::{Words, config::Config, decide::Source, entry::Entry, strategy::Strategy};

fn config(value: &Value) -> Config {
    Config::read(Some(value), &|| "0a1b2c3d".to_owned()).expect("a configuration")
}

fn dense() -> Config {
    config(&json!({
        "embedding_model_type": "TEXT_EMBEDDING", "embedding_model_id": "m", "embedding_dimension": 3,
        "llm_id": "l", "max_infer_size": 2,
    }))
}

fn sparse() -> Config {
    config(&json!({"embedding_model_type": "SPARSE_ENCODING", "embedding_model_id": "m"}))
}

fn ask(body: &Value) -> Ask {
    Ask::read(body).expect("a search")
}

fn full() -> Ask {
    ask(&json!({
        "query": "tea", "k": 3, "min_score": 0.5, "namespace": {"user": "bob"}, "tags": {"t": "1"},
        "filter": {"exists": {"field": "x"}},
    }))
}

/// What the facts of [`full`] have to match.
fn filters() -> Value {
    json!([
        {"term": {"namespace.user": "bob"}}, {"term": {"tags.t": "1"}},
        {"term": {"memory_container_id": "box"}}, {"term": {"owner_id": "bob"}},
        {"exists": {"field": "x"}},
    ])
}

fn own() -> Value {
    json!({"term": {"owner_id": "bob"}})
}

fn excluded() -> Value {
    json!({"excludes": ["memory_embedding"]})
}

#[test]
fn facts_are_found_by_vectors() {
    let neural = json!({
        "query_text": "tea", "model_id": "m", "k": 3, "filter": {"bool": {"filter": filters()}},
    });
    let expected = json!({
        "query": {"neural": {"memory_embedding": neural}}, "size": 3, "_source": excluded(),
        "min_score": 0.5,
    });
    assert_eq!(
        full().semantic(&dense(), "box", Some(own())),
        Some(expected)
    );
}

#[test]
fn facts_are_found_by_what_words_mean() {
    let query =
        json!({"neural_sparse": {"memory_embedding": {"query_text": "tea", "model_id": "m"}}});
    let expected = json!({
        "query": {"bool": {"must": [query], "filter": [{"term": {"memory_container_id": "box"}}]}},
        "size": 10, "_source": excluded(),
    });
    let found = ask(&json!({"query": "tea"})).semantic(&sparse(), "box", None);
    assert_eq!(found, Some(expected));
}

#[test]
fn facts_are_found_by_meaning_and_words() {
    let found = full()
        .hybrid(&dense(), "box", Some(own()))
        .expect("a search");
    let neural = json!({"query_text": "tea", "model_id": "m", "k": 3});
    let hybrid = json!({
        "queries": [{"match": {"memory": "tea"}}, {"neural": {"memory_embedding": neural}}],
        "filter": {"bool": {"filter": filters()}},
    });
    assert_eq!(found["query"], json!({"hybrid": hybrid}));
    let processor =
        &found["search_pipeline"]["phase_results_processors"][0]["normalization-processor"];
    let expected = json!({
        "normalization": {"technique": "min_max"},
        "combination": {"technique": "arithmetic_mean", "parameters": {"weights": [0.5, 0.5]}},
    });
    assert_eq!(*processor, expected);
    let ask = ask(&json!({"query": "tea", "bm25_weight": 0.9, "neural_weight": 0.1}));
    let found = ask.hybrid(&sparse(), "box", None).expect("a search");
    let weights = "/search_pipeline/phase_results_processors/0/normalization-processor/combination/parameters/weights";
    assert_eq!(found.pointer(weights), Some(&json!([0.9, 0.1])));
}

#[test]
fn a_container_without_a_model_finds_nothing_by_meaning() {
    let container = config(&json!({}));
    assert_eq!(full().semantic(&container, "box", None), None);
    assert_eq!(full().hybrid(&container, "box", None), None);
}

#[rstest]
#[case::no_query(json!({}), "query cannot be null or blank")]
#[case::a_blank_query(json!({"query": " "}), "query cannot be null or blank")]
#[case::none_wanted(json!({"query": "x", "k": 0}), "k must be between 1 and 10000")]
#[case::too_many_wanted(json!({"query": "x", "k": 10001}), "k must be between 1 and 10000")]
#[case::weights_over_one(
    json!({"query": "x", "bm25_weight": 1.5, "neural_weight": -0.5}),
    "bm25_weight and neural_weight must be between 0.0 and 1.0"
)]
#[case::weights_that_are_not_all(
    json!({"query": "x", "bm25_weight": 0.75}),
    "bm25_weight and neural_weight must sum to 1.0, got 1.25"
)]
#[case::a_word_for_a_number(json!({"query": "x", "min_score": "y"}), "For input string: \"y\"")]
fn a_search_that_cannot_be(#[case] body: Value, #[case] reason: &str) {
    let refused = Ask::read(&body).expect_err("no search");
    assert_eq!((refused.status, refused.reason.as_str()), (400, reason));
}

#[rstest]
#[case::the_fewest(json!({"query": "x", "k": 1}))]
#[case::the_most(json!({"query": "x", "k": 10000}))]
#[case::only_words(json!({"query": "x", "bm25_weight": 1, "neural_weight": 0}))]
#[case::nearly_all(json!({"query": "x", "bm25_weight": 0.5, "neural_weight": 0.4995}))]
fn a_search_at_the_limits(#[case] body: Value) {
    assert!(Ask::read(&body).is_ok());
}

#[rstest]
#[case::a_whole_one("k")]
#[case::a_part("min_score")]
fn a_number_that_is_none_has_the_error_of_java(#[case] name: &str) {
    let refused = Ask::read(&json!({"query": "x", name: "y"})).expect_err("no search");
    assert_eq!(refused.kind, "number_format_exception");
}

#[test]
fn new_facts_are_compared_with_those_of_the_same_strategy() {
    let strategy = Strategy::read(&json!({"id": "sem", "type": "SEMANTIC"})).expect("a strategy");
    let entry = Entry::read(&json!({})).expect("an entry");
    let space = Words::from([("user".to_owned(), "bob".to_owned())]);
    let source = Source {
        container: "box",
        owner: Some("bob"),
        strategy: &strategy,
        space: &space,
        entry: &entry,
    };
    let facts = ["a", "b", "c"].map(str::to_owned);
    let searches = like_facts(&dense(), source, &facts);
    assert_eq!(searches.len(), 2, "as many as the container says");
    let filters = json!([
        {"term": {"namespace.user": "bob"}}, {"term": {"namespace_size": 1}},
        {"term": {"strategy_id": "sem"}}, {"term": {"memory_container_id": "box"}},
        {"term": {"owner_id": "bob"}},
    ]);
    let neural = json!({"query_text": "a", "model_id": "m", "k": 2, "filter": {"bool": {"filter": filters}}});
    let expected = json!({
        "query": {"neural": {"memory_embedding": neural}}, "size": 2, "_source": excluded(),
    });
    assert_eq!(searches[0], expected);
}
