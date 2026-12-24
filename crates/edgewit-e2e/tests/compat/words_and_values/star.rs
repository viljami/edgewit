//! A lone `*`, `_exists_`, phrases and `minimum_should_match` in a query string.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use rstest::rstest;
use serde_json::{Value, json};

use super::{refusal, search};

/// A `*` is the documents that have a field, scored as a word of it; a clause alone is not counted.
#[rstest]
#[case::star_boosted(json!({"query_string": {"query": "*^3", "fields": ["e"]}}), "0:3.000 1:3.000 2:3.000 3:3.000 4:3.000")]
#[case::every_document_boosted(json!({"query_string": {"query": "*:*^3", "fields": ["zz"]}}), "0:3.000 1:3.000 2:3.000 3:3.000 4:3.000")]
#[case::field_star_boosted(json!({"query_string": {"query": "e:*^3", "fields": ["e"]}}), "0:3.000 1:3.000 2:3.000 3:3.000 4:3.000")]
#[case::star_on_the_best_field(json!({"query_string": {"query": "*", "fields": ["e^2", "k"]}}), "0:2.000 1:2.000 2:2.000 3:2.000 4:2.000")]
#[case::star_on_most_fields(json!({"query_string": {"query": "*", "fields": ["e^2", "k"], "type": "most_fields"}}), "0:3.000 1:3.000 4:3.000 2:2.000 3:2.000")]
#[case::star_with_a_tie_breaker(json!({"query_string": {"query": "*", "fields": ["e^2", "k"], "tie_breaker": 0.5}}), "0:2.500 1:2.500 4:2.500 2:2.000 3:2.000")]
#[case::star_on_an_unmapped_field(json!({"query_string": {"query": "*", "fields": ["zz"]}}), "")]
#[case::star_on_a_default_field(json!({"query_string": {"query": "*", "default_field": "k"}}), "0:1.000 1:1.000 4:1.000")]
#[case::star_on_a_default_pattern(json!({"query_string": {"query": "*", "default_field": "o.*"}}), "0:1.000 1:1.000")]
#[case::star_on_every_field(json!({"query_string": {"query": "*", "default_field": "*"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::star_in_a_group(json!({"query_string": {"query": "k:(*)", "fields": ["e"]}}), "0:1.000 1:1.000 4:1.000")]
#[case::star_among_words(json!({"query_string": {"query": "* fox", "fields": ["k^2", "t"]}}), "0:4.000 1:2.000 4:2.000 2:1.262 3:1.000")]
#[case::no_star(json!({"query_string": {"query": "NOT *", "fields": ["k"]}}), "2:0.000 3:0.000")]
#[case::exists_boosted(json!({"query_string": {"query": "_exists_:k^2", "fields": ["e"]}}), "0:2.000 1:2.000 4:2.000")]
#[case::exists_quoted(json!({"query_string": {"query": "_exists_:\"k\"", "fields": ["e"]}}), "0:1.000 1:1.000 4:1.000")]
#[case::exists_grouped(json!({"query_string": {"query": "_exists_:(k)", "fields": ["e"]}}), "0:1.000 1:1.000 4:1.000")]
#[case::exists_by_a_pattern(json!({"query_string": {"query": "_exists_:o.\\*", "fields": ["e"]}}), "0:1.000 1:1.000")]
#[case::exists_fuzzy(json!({"query_string": {"query": "_exists_:k~", "fields": ["e"]}}), "")]
#[case::required_and_counted(json!({"query_string": {"query": "+dog", "fields": ["e"], "minimum_should_match": "1"}}), "")]
#[case::required_group_and_counted(json!({"query_string": {"query": "+(dog fox)", "fields": ["e"], "minimum_should_match": "1"}}), "")]
#[case::boosted_group_counted(json!({"query_string": {"query": "(dog fox)^2", "fields": ["e"], "minimum_should_match": "2"}}), "2:1.109")]
#[case::alone_and_not_counted(json!({"query_string": {"query": "dog", "fields": ["e"], "minimum_should_match": "2"}}), "4:0.365 2:0.277")]
#[case::alone_with_and(json!({"query_string": {"query": "dog", "fields": ["e"], "default_operator": "and", "minimum_should_match": "2"}}), "4:0.365 2:0.277")]
#[case::left_of_two_and_counted(json!({"query_string": {"query": "the \"dog\"", "fields": ["e"], "minimum_should_match": "2"}}), "")]
#[case::left_of_words_and_not_counted(json!({"query_string": {"query": "the dog", "fields": ["e"], "minimum_should_match": "2"}}), "4:0.365 2:0.277")]
#[case::words_of_the_field_left(json!({"query_string": {"query": "the a", "fields": ["s", "t"], "minimum_should_match": "100%"}}), "2:0.575")]
#[case::phrase_on_most_fields(json!({"query_string": {"query": "\"the quick\"", "fields": ["e", "t"], "type": "most_fields"}}), "0:0.837 1:0.365")]
#[case::phrase_with_bool_prefix(json!({"query_string": {"query": "\"the quick\"", "fields": ["e", "t"], "type": "bool_prefix"}}), "0:0.837 1:0.365")]
#[case::phrase_on_the_best_field(json!({"query_string": {"query": "\"the quick\"", "fields": ["e", "t"]}}), "0:0.560 1:0.365")]
#[case::star_without_fields(json!({"query_string": {"query": "*^2"}}), "0:2.000 1:2.000 2:2.000 3:2.000 4:2.000")]
#[case::boosted_word(json!({"query_string": {"query": "(dog)^2", "fields": ["e"]}}), "4:0.730 2:0.555")]
#[case::boosted_word_not_counted(json!({"query_string": {"query": "(dog)^2", "fields": ["e"], "minimum_should_match": "2"}}), "4:0.730 2:0.555")]
#[case::boosted_twice(json!({"query_string": {"query": "((dog fox)^2)^3", "fields": ["e"], "minimum_should_match": "2"}}), "2:3.327")]
#[case::words_across_fields(json!({"query_string": {"query": "the a", "fields": ["s", "t"], "type": "cross_fields", "minimum_should_match": "100%"}}), "2:0.575")]
#[case::simple_star_in_a_group(json!({"simple_query_string": {"query": "(*)", "fields": ["k"]}}), "")]
#[tokio::test]
async fn stars_and_counted_clauses(#[case] query: Value, #[case] expected: &str) {
    assert_eq!(search(&query).await, expected);
}

#[rstest]
#[case::wild_field(json!({"query_string": {"query": "e*:fox", "fields": ["e"]}}), "Failed to parse query [e*:fox]")]
#[case::any_letter_field(json!({"query_string": {"query": "?:fox", "fields": ["e"]}}), "Failed to parse query [?:fox]")]
#[tokio::test]
async fn fields_with_an_unescaped_wildcard_do_not_parse(
    #[case] query: Value,
    #[case] reason: &str,
) {
    assert_eq!(refusal(&query).await, reason);
}
