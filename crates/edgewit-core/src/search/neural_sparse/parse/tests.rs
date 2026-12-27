//! Which queries are read, and what is said of the others. The texts are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::json_tree;

fn read(body: &Value) -> Result<NeuralSparse, String> {
    let node = json_tree::parse(&body.to_string()).unwrap();
    given(&node).map_err(|refused| refused.reason)
}

#[test]
fn a_query_says_what_to_search_for() {
    let words = json!({"e": {
        "query_tokens": {"a": 1.5, "b": "2"}, "boost": 3, "max_token_score": 3.5, "_name": "n",
        "method_parameters": {"top_n": 1, "k": 1, "heap_factor": 0.5},
    }});
    let expected = NeuralSparse {
        field: "e".to_owned(),
        words: Some(vec![("a".to_owned(), 1.5), ("b".to_owned(), 2.0)]),
        boost: 3.0,
        ..NeuralSparse::default()
    };
    assert_eq!(read(&words), Ok(expected));
    let text = json!({"e": {"query_text": 5, "analyzer": "standard"}});
    let expected = NeuralSparse {
        field: "e".to_owned(),
        text: Some("5".to_owned()),
        analyzer: Some("standard".to_owned()),
        boost: 1.0,
        ..NeuralSparse::default()
    };
    assert_eq!(read(&text), Ok(expected));
}

#[test]
fn a_filter_is_noted() {
    let filter =
        json!({"e": {"query_text": "x", "method_parameters": {"filter": {"match_all": {}}}}});
    assert!(read(&filter).unwrap().has_filter);
}

#[rstest]
#[case::no_field(json!({}), "[neural_sparse] query doesn't support multiple fields, found [neural_sparse] and [null]")]
#[case::two_fields(json!({"e": {"query_text": "x"}, "f": {}}), "[neural_sparse] query doesn't support multiple fields, found [e] and [f]")]
#[case::nothing(json!({"e": 3}), "either query_text field or query_tokens field must be provided for [neural_sparse] query")]
#[case::empty_text(json!({"e": {"query_text": ""}}), "query_text field can not be empty")]
#[case::empty_model(json!({"e": {"query_text": "x", "model_id": ""}}), "model_id field can not be empty")]
#[case::empty_analyzer(json!({"e": {"query_text": "x", "analyzer": ""}}), "analyzer field can not be empty")]
#[case::unknown(json!({"e": {"query_text": "x", "z": 1}}), "[neural_sparse] query does not support [z] field")]
#[case::unknown_object(json!({"e": {"z": {}}}), "[neural_sparse] unknown token [START_OBJECT] after [z]")]
#[case::list(json!({"e": {"query_text": ["x"]}}), "[neural_sparse] unknown token [START_ARRAY] after [query_text]")]
#[case::null(json!({"e": {"query_text": null}}), "[neural_sparse] unknown token [VALUE_NULL] after [query_text]")]
#[case::list_of_words(json!({"e": {"query_tokens": [1]}}), "[neural_sparse] query does not support [query_tokens] field")]
#[case::list_of_methods(json!({"e": {"method_parameters": []}}), "[neural_sparse] method_parameters must be an object")]
#[case::blank_text(json!({"e": {"query_text": " ", "model_id": "m"}}), "query_text and model_id cannot be null")]
#[case::blank_model(json!({"e": {"query_text": "x", "model_id": " "}}), "query_text and model_id cannot be null")]
#[case::weight(json!({"e": {"query_tokens": {"a": "x"}}}), "For input string: \"x\"")]
#[case::method(json!({"e": {"method_parameters": {"z": 1}}}), "[neural_sparse] unknown field [z]")]
#[case::method_object(json!({"e": {"method_parameters": {"k": {}}}}), "[neural_sparse] unknown token [START_OBJECT] after [k]")]
#[case::no_hits(json!({"e": {"method_parameters": {"k": 0}}}), "[neural_sparse] k must be a positive integer")]
#[case::no_top(json!({"e": {"method_parameters": {"top_n": 0}}}), "[neural_sparse] top_n must be a positive integer")]
#[case::no_heap(json!({"e": {"method_parameters": {"heap_factor": 0}}}), "[neural_sparse] heap_factor must be a positive float")]
fn a_wrong_query_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(read(&body), Err(reason.to_owned()));
}

#[rstest]
#[case::null(json!(null), "VALUE_NULL")]
#[case::object(json!({"a": 1}), "START_OBJECT")]
fn a_weight_is_a_number(#[case] weight: Value, #[case] token: &str) {
    let refused = read(&json!({"e": {"query_tokens": {"a": weight}}})).unwrap_err();
    let start = format!("Current token ({token}) not numeric, cannot use numeric value accessors");
    assert!(refused.starts_with(&start), "{refused}");
}

#[test]
fn there_is_one_way_to_find_words() {
    let both = json!({"query_text": "x", "model_id": "m", "analyzer": "a"});
    let refused = read(&json!({"e": both})).unwrap_err();
    let start =
        "Cannot use both [model_id: m] and [analyzer: a] for neural sparse query tokenization.";
    assert!(refused.starts_with(start), "{refused}");
    // Neither is used when the words are there.
    let mut words = both;
    words["query_tokens"] = json!({"a": 1});
    assert!(read(&json!({"e": words})).is_ok());
}

/// OpenSearch has no place in these errors themselves; the query around them says how far it had read.
#[rstest]
#[case::no_words(r#"{"f":{}}"#, "[1:53]")]
#[case::text_for_the_words(r#"{"f" : "x" }"#, "[1:59]")]
#[case::empty_text(r#"{"f":{"query_text":""}}"#, "[1:68]")]
#[case::weight(r#"{"f":{"query_tokens":{"a":"x"}}}"#, "[1:72]")]
#[case::weight_of_no_number(r#"{"f":{"query_tokens":{"a":true}}}"#, "[1:72]")]
#[case::boost(r#"{"f":{"query_tokens":{"a":1},"boost":"z"}}"#, "[1:83]")]
#[case::negative_boost(r#"{"f":{"boost":-1}}"#, "[1:60]")]
#[case::count(r#"{"f":{"method_parameters":{"k":"z"}}}"#, "[1:77]")]
fn a_query_around_a_wrong_one_says_where_it_is(#[case] query: &str, #[case] place: &str) {
    let body = format!(r#"{{"query":{{"bool":{{"should":[{{"neural_sparse":{query} }}] }} }}  }}"#);
    let body = json_tree::parse(&body).unwrap();
    let refused = query::parse(&body.fields().unwrap()[0].value).unwrap_err();
    let expected = format!("{place} [bool] failed to parse field [should]");
    assert_eq!(refused.reason, expected);
}

#[test]
fn two_ways_to_find_words_are_refused_without_a_place() {
    let wrong = json!({"bool": {"should": [
        {"neural_sparse": {"f": {"query_text": "x", "model_id": "a", "analyzer": "b"}}}
    ]}});
    let refused = query::parse(&json_tree::parse(&wrong.to_string()).unwrap()).unwrap_err();
    let expected = "Cannot use both [model_id: a] and [analyzer: b]";
    assert!(refused.reason.starts_with(expected), "{}", refused.reason);
}
