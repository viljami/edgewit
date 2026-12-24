//! The words and the numbers in a text that number, date, address and boolean fields are compared with.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/>

use rstest::rstest;
use serde_json::{Value, json};

use super::{refusal, search};

/// An `analyzer` in the query cuts the text for any field.
#[rstest]
#[case::one_or_the_other(json!({"match": {"n": {"query": "1 2", "analyzer": "standard"}}}), "1:1.000 2:1.000")]
#[case::both(json!({"match": {"n": {"query": "1 2", "operator": "and", "analyzer": "standard"}}}), "")]
#[case::punctuation_dropped(json!({"match": {"n": {"query": ">1", "analyzer": "standard"}}}), "1:1.000")]
#[case::two_matched_of_two(json!({"match": {"n": {"query": "1 2", "minimum_should_match": "2", "analyzer": "standard"}}}), "")]
#[case::one_does_not_fit(json!({"match": {"n": {"query": "fox 1", "lenient": true, "analyzer": "standard"}}}), "1:1.000")]
#[case::no_words(json!({"match": {"n": {"query": "1", "analyzer": "stop"}}}), "")]
#[case::no_words_find_all(json!({"match": {"n": {"query": "1", "analyzer": "stop", "zero_terms_query": "all"}}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::boosted(json!({"match": {"n": {"query": "1 2", "boost": 2, "analyzer": "standard"}}}), "1:2.000 2:2.000")]
#[case::date(json!({"match": {"d": {"query": "2024-01-01", "analyzer": "whitespace"}}}), "1:1.000")]
#[case::address(json!({"match": {"i": {"query": "10.0.0.1 10.0.0.2", "analyzer": "whitespace"}}}), "2:1.000")]
#[case::boolean(json!({"match": {"b": {"query": "true false", "lenient": true, "analyzer": "standard"}}}), "3:0.131")]
#[case::phrase_without_words(json!({"match_phrase": {"n": {"query": "1", "analyzer": "stop"}}}), "")]
#[case::normalized(json!({"match": {"u": {"query": "FOX dog", "analyzer": "whitespace", "lenient": true}}}), "0:1.000")]
#[case::several_fields(json!({"multi_match": {"query": "fox 1", "fields": ["n", "k"], "lenient": true, "analyzer": "standard"}}), "0:1.000 1:1.000")]
#[case::every_field(json!({"query_string": {"query": ">2", "fields": ["*"], "lenient": true, "analyzer": "standard"}}), "2:1.000")]
#[tokio::test]
async fn the_words_of_an_analyzer_are_compared_each(#[case] query: Value, #[case] expected: &str) {
    assert_eq!(search(&query).await, expected);
}

#[rstest]
#[case::word_of_several(json!({"match": {"n": {"query": "fox 1", "analyzer": "standard"}}}), "failed to create query: For input string: \"fox\"")]
#[case::two_points(json!({"term": {"n": "1.2.3"}}), "failed to create query: multiple points")]
#[case::empty(json!({"term": {"n": ""}}), "failed to create query: empty String")]
#[case::nan(json!({"term": {"x": "NaN"}}), "failed to create query: [double] supports only finite values, but got [NaN]")]
#[case::infinite(json!({"term": {"x": "Infinity"}}), "failed to create query: [double] supports only finite values, but got [Infinity]")]
#[case::half(json!({"range": {"n": {"gte": "x"}}}), "failed to create query: For input string: \"x\"")]
#[tokio::test]
async fn texts_that_a_field_cannot_hold(#[case] query: Value, #[case] reason: &str) {
    assert_eq!(refusal(&query).await, reason);
}

/// A number in a text is read as Java reads it.
#[rstest]
#[case::leading_zeros(json!({"term": {"l": "007"}}), "0:1.000")]
#[case::plus(json!({"term": {"n": "+1"}}), "1:1.000")]
#[case::trailing_point(json!({"term": {"n": "1."}}), "1:1.000")]
#[case::leading_point(json!({"term": {"x": ".5"}}), "0:1.000")]
#[case::exponent(json!({"term": {"x": "1.6e1"}}), "4:1.000")]
#[case::suffix(json!({"term": {"x": "0.5d"}}), "0:1.000")]
#[case::float(json!({"term": {"h": "1.5f"}}), "0:1.000")]
#[case::scaled(json!({"term": {"c": "01.5"}}), "0:1.000")]
#[case::in_a_list(json!({"terms": {"n": ["01", "02"]}}), "1:1.000 2:1.000")]
#[case::range(json!({"range": {"n": {"gte": "03"}}}), "3:1.000 4:1.000")]
#[case::range_to_infinity(json!({"range": {"x": {"gte": "1", "lte": "Infinity"}}}), "4:1.000")]
#[case::in_a_match(json!({"match": {"l": {"query": "007"}}}), "0:1.000")]
#[case::query_string(json!({"query_string": {"query": "l:007", "fields": ["e"]}}), "0:1.000")]
#[tokio::test]
async fn texts_of_numbers(#[case] query: Value, #[case] expected: &str) {
    assert_eq!(search(&query).await, expected);
}
