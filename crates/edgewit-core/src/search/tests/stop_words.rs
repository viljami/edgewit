//! Clauses of a query string that the analyzer leaves no words of. The compat tests hold the same queries against OpenSearch.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// `e` has the analyzer `english` and `s` `stop`; `t` keeps every word, and `k` is a keyword.
#[fixture]
#[once]
fn items() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "e": {"type": "text", "analyzer": "english"},
        "s": {"type": "text", "analyzer": "stop"},
        "t": {"type": "text"},
        "k": {"type": "keyword"},
    }}))
    .unwrap();
    let analyzers = meta.mappings.analyzers.clone();
    meta.mappings.bind(&analyzers).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let documents = ["the quick fox", "quick", "a fox and the dog", "the", "dog"];
    for (id, text) in documents.iter().enumerate() {
        items.put(
            &id.to_string(),
            &json!({"e": text, "s": text, "t": text, "k": text}),
        );
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::required(json!({"query_string": {"query": "fox AND the", "fields": ["e"]}}), "0 2")]
#[case::first(json!({"query_string": {"query": "the AND fox", "fields": ["e"]}}), "0 2")]
#[case::plus(json!({"query_string": {"query": "+the fox", "fields": ["e"]}}), "0 2")]
#[case::all_words_required(json!({"query_string": {"query": "the^2 fox", "fields": ["e"], "default_operator": "and"}}), "0 2")]
#[case::phrase(json!({"query_string": {"query": "fox AND \"the a\"", "fields": ["e"]}}), "0 2")]
#[case::group(json!({"query_string": {"query": "fox AND (the OR a)", "fields": ["e"]}}), "0 2")]
#[case::field_of_a_group(json!({"query_string": {"query": "t:fox AND e:(the a)", "fields": ["e"]}}), "0 2")]
#[case::negated_group(json!({"query_string": {"query": "fox -(the a) dog -(the OR a)", "fields": ["e"], "default_operator": "and"}}), "2")]
#[case::left_in_a_group(json!({"query_string": {"query": "fox AND (the AND dog)", "fields": ["e"]}}), "2")]
#[case::alone(json!({"query_string": {"query": "the", "fields": ["e"]}}), "")]
#[case::negated_alone(json!({"query_string": {"query": "NOT the", "fields": ["e"]}}), "")]
#[case::only_a_negation_left(json!({"query_string": {"query": "+the -fox", "fields": ["e"]}}), "1 3 4")]
#[case::and_reaches_past_it(json!({"query_string": {"query": "\"dog\" \"the\" AND fox", "fields": ["e"]}}), "2")]
#[case::or_reaches_past_it(json!({"query_string": {"query": "\"dog\" \"the\" OR fox", "fields": ["e"], "default_operator": "and"}}), "0 2 4")]
#[case::one_field_keeps_it(json!({"query_string": {"query": "fox AND the", "fields": ["e", "t"]}}), "0 2")]
#[case::no_field_keeps_it(json!({"query_string": {"query": "dog AND the", "fields": ["e", "s"]}}), "2 4")]
#[case::keyword_keeps_it(json!({"query_string": {"query": "fox AND the", "fields": ["e", "k"]}}), "")]
#[case::counted_words(json!({"query_string": {"query": "quick the fox", "fields": ["e"], "minimum_should_match": "100%"}}), "0")]
#[case::named_analyzer(json!({"query_string": {"query": "fox AND the", "fields": ["t"], "analyzer": "stop"}}), "0 2")]
#[case::named_analyzer_on_a_keyword(json!({"query_string": {"query": "dog AND the", "fields": ["k"], "analyzer": "stop"}}), "4")]
#[case::quote_analyzer(json!({"query_string": {"query": "fox AND \"the\"", "fields": ["t"], "quote_analyzer": "stop"}}), "0 2")]
#[case::words_have_another_analyzer(json!({"query_string": {"query": "dog AND the", "fields": ["t"], "quote_analyzer": "stop"}}), "2")]
#[case::range(json!({"query_string": {"query": "fox AND e:>the", "fields": ["e"]}}), "")]
#[case::unmapped(json!({"query_string": {"query": "fox AND zz:the", "fields": ["e"]}}), "")]
#[case::simple_required(json!({"simple_query_string": {"query": "fox + the", "fields": ["e"]}}), "0 2")]
#[case::simple_first(json!({"simple_query_string": {"query": "the + fox", "fields": ["e"]}}), "0 2")]
#[case::simple_all_words(json!({"simple_query_string": {"query": "quick the fox", "fields": ["e"], "default_operator": "and"}}), "0")]
#[case::simple_negated(json!({"simple_query_string": {"query": "fox + -the", "fields": ["e"]}}), "0 2")]
#[case::simple_negated_alone(json!({"simple_query_string": {"query": "-the", "fields": ["e"]}}), "")]
#[case::simple_group(json!({"simple_query_string": {"query": "fox + (the | a)", "fields": ["e"]}}), "0 2")]
#[case::simple_operator_goes_on(json!({"simple_query_string": {"query": "dog the + fox", "fields": ["e"]}}), "2")]
#[case::simple_operator_waits(json!({"simple_query_string": {"query": "dog + the fox", "fields": ["e"]}}), "2")]
#[case::simple_star(json!({"simple_query_string": {"query": "*", "fields": ["e"]}}), "0 1 2 3 4")]
#[case::simple_star_with_spaces(json!({"simple_query_string": {"query": " * ", "fields": ["zz"]}}), "0 1 2 3 4")]
#[case::simple_star_among_others(json!({"simple_query_string": {"query": "fox + *", "fields": ["e"]}}), "0 2")]
fn a_clause_without_words_is_dropped(items: &Items, #[case] query: Value, #[case] expected: &str) {
    let mut found = items.ids(&json!({"query": query}));
    found.sort();
    assert_eq!(found.join(" "), expected);
}
