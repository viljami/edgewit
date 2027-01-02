//! What a query asks, and how it is shown.

use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    json_tree,
    search::{query, sort::score_value},
};

fn read(params: &Value) -> NeuralSparse {
    let node = json_tree::parse(&json!({"e": params}).to_string()).unwrap();
    given(&node).unwrap()
}

fn mappings() -> Mappings {
    let mapping = json!({"properties": {
        "e": {"type": "rank_features"},
        "v": {"type": "sparse_vector", "method": {"name": "seismic"}},
        "t": {"type": "text"},
    }});
    Mappings::parse(&mapping).unwrap()
}

#[rstest]
#[case::text(json!({"query_text": "x", "model_id": "m"}), Some("m"))]
#[case::with_words(json!({"query_tokens": {"x": 1}, "query_text": "x", "model_id": "m"}), None)]
#[case::by_an_analyzer(json!({"query_text": "x"}), None)]
fn a_model_is_asked_when_it_is_named_and_there_are_no_words(
    #[case] params: Value,
    #[case] model: Option<&str>,
) {
    assert_eq!(read(&params).asks(), model);
}

#[test]
fn the_words_of_a_model_go_into_the_query() {
    let params = json!({"query_text": "x", "model_id": "m", "boost": 2});
    let mut query = json!({"neural_sparse": {"e": params}})
        .as_object()
        .unwrap()
        .clone();
    read(&params).answered(&mut query, json!({"x": 1.5}));
    let params =
        json!({"query_text": "x", "model_id": "m", "boost": 2, "query_tokens": {"x": 1.5}});
    assert_eq!(
        Value::Object(query),
        json!({"neural_sparse": {"e": params}})
    );
}

#[rstest]
#[case::words(json!({"query_tokens": {"a.b": 1.5, "c": 1}}), "FeatureQuery(field=e, feature=c, function=LinearFunction) (FeatureQuery(field=e, feature=a.b, function=LinearFunction))^1.5")]
#[case::a_word_that_comes_twice(json!({"query_text": "c c", "analyzer": "standard"}), "FeatureQuery(field=e, feature=c, function=LinearFunction)")]
#[case::nothing(json!({"query_tokens": {}}), "")]
fn a_query_is_shown_as_lucene_shows_it(#[case] params: Value, #[case] shown: &str) {
    assert_eq!(describe(&mappings(), &read(&params)), shown);
}

#[test]
fn the_analyzer_of_bert_weighs_words() {
    let query = read(&json!({"query_text": "the motor"}));
    let words = query.words(&mappings().analyzers, false).unwrap();
    let [(the, small), (motor, large)] = words.as_slice() else {
        panic!("{words:?}");
    };
    assert_eq!((the.as_str(), motor.as_str()), ("the", "motor"));
    assert!(*small < 1.0 && *large > 5.0, "{words:?}");
}

#[rstest]
#[case::another_field("t", json!({"query_tokens": {"x": 1}}), "[neural_sparse] query only works on [rank_features] fields")]
#[case::no_field("n", json!({"query_tokens": {"x": 1}}), "[neural_sparse] query only works on [rank_features] fields")]
#[case::filter("e", json!({"query_tokens": {"x": 1}, "method_parameters": {"filter": {"match_all": {}}}}), "[neural_sparse] [method_parameters.filter] only works on [sparse_vector] fields")]
#[case::word_for_a_token("v", json!({"query_tokens": {"x": 1}}), "Query tokens should be valid integer")]
#[case::token_below_0("v", json!({"query_tokens": {"-1": 1}}), "Query tokens should be non-negative integer!")]
#[case::weight_of_a_token("v", json!({"query_tokens": {"x": 0}}), "weight must be in (0, 64.0], got: 0.0")]
#[case::nothing_to_say("e", json!({"query_tokens": {"x": 0}}), "weight must be in (0, 64.0], got: 0.0")]
#[case::too_much("e", json!({"query_tokens": {"x": 64.5}}), "weight must be in (0, 64.0], got: 64.5")]
#[case::no_analyzer("e", json!({"query_text": "x", "analyzer": "nope"}), "Analyzer [nope] not found in shard context. ")]
fn a_query_that_does_not_fit_the_index_is_refused(
    #[case] field: &str,
    #[case] params: Value,
    #[case] reason: &str,
) {
    let mut query = read(&params);
    field.clone_into(&mut query.field);
    assert_eq!(query.read(&mappings()).unwrap_err().reason, reason);
}

#[test]
fn a_filter_stands_beside_the_words() {
    let params = json!({"query_tokens": {"0": 2}, "boost": 3, "method_parameters": {"k": 5, "filter": {"match_all": {}}}});
    let query = json!({"neural_sparse": {"v": params}});
    let Query::Bool(both) = query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap()
    else {
        panic!("no bool");
    };
    assert_eq!(both.boost.to_bits(), 3.0_f32.to_bits());
    assert_eq!(both.filter, [Query::MatchAll { boost: 1.0 }]);
    let [Query::NeuralSparse(words)] = both.should.as_slice() else {
        panic!("{:?}", both.should);
    };
    assert_eq!(words.boost.to_bits(), 1.0_f32.to_bits());
    assert_eq!(words.read(&mappings()).unwrap(), [("0".to_owned(), 2.0)]);
}

#[test]
fn the_largest_weight_is_taken() {
    let query = read(&json!({"query_tokens": {"x": 64}}));
    assert_eq!(query.read(&mappings()).unwrap(), [("x".to_owned(), 64.0)]);
}

#[rstest]
#[case::strong(Part::Strong, &["b"])]
#[case::weak(Part::Weak, &["a"])]
fn a_part_of_a_query_has_a_part_of_its_words(#[case] part: Part, #[case] words: &[&str]) {
    let mut params = json!({"query_tokens": {"a": 1, "b": 4}})
        .as_object()
        .unwrap()
        .clone();
    let prune = Prune::new(crate::prune::Kind::MaxRatio, 0.5).unwrap();
    part.put(prune, &mut params);
    let kept = read(&params.into()).read(&mappings()).unwrap();
    let kept: Vec<_> = kept.iter().map(|(word, _)| word.as_str()).collect();
    assert_eq!(kept, words);
}

#[test]
fn a_query_for_a_model_that_was_not_asked_is_refused() {
    let query = json!({"neural_sparse": {"e": {"query_text": "x", "model_id": "m"}}});
    let node = json_tree::parse(&query.to_string()).unwrap();
    assert!(query::parse(&node).is_err());
}

#[rstest]
#[case::words("e", "bert-uncased", json!([["hello", 6.937_756_5], ["world", 3.420_868_6]]))]
#[case::numbers("v", "bert-uncased", json!([["7592", 6.937_756_5], ["2088", 3.420_868_6]]))]
#[case::numbers_of_another_model("v", "mbert-uncased", json!([["29155", 3.848_525_3], ["10228", 1.518_8]]))]
fn an_analyzer_gives_a_sparse_vector_the_numbers_of_its_pieces(
    #[case] field: &str,
    #[case] analyzer: &str,
    #[case] expected: Value,
) {
    let query = json!({field: {"query_text": "hello world", "analyzer": analyzer}});
    let node = json_tree::parse(&query.to_string()).unwrap();
    let mut found = given(&node).unwrap().read(&mappings()).unwrap();
    found.sort_by(|(_, one), (_, other)| other.total_cmp(one));
    let found: Vec<_> = found
        .into_iter()
        .map(|(word, weight)| json!([word, score_value(weight)]))
        .collect();
    assert_eq!(json!(found), expected);
}
