//! What a query compares with a field when its text is not simply one word of it. The compat tests hold the same queries
//! against OpenSearch.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// `e` has the analyzer `english` and `s` `stop`; `t` keeps every word.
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
        "n": {"type": "integer"},
        "l": {"type": "long"},
        "x": {"type": "double"},
        "d": {"type": "date"},
        "i": {"type": "ip"},
        "b": {"type": "boolean"},
        "o": {"properties": {"p": {"type": "keyword"}, "q": {"type": "text"}}},
        "ne": {"type": "nested", "properties": {"z": {"type": "keyword"}}},
        "a": {"type": "alias", "path": "n"},
        "u": {"type": "keyword", "normalizer": "lowercase"},
        "h": {"type": "float"},
        "c": {"type": "scaled_float", "scaling_factor": 10},
    }}))
    .unwrap();
    let analyzers = meta.mappings.analyzers.clone();
    meta.mappings.bind(&analyzers).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let documents = [
        json!({"e": "the quick fox", "s": "the quick fox", "t": "the quick fox", "k": "fox", "n": 0, "l": 7, "x": 0.5, "h": 1.5, "c": 1.5, "u": "Fox", "o": {"p": "one"}}),
        json!({"e": "quick", "s": "quick", "t": "quick", "k": "quick", "n": 1, "d": "2024-01-01", "o": {"q": "two"}}),
        json!({"e": "a fox and the dog", "s": "a fox and the dog", "t": "a fox and the dog", "n": 2, "i": "10.0.0.1", "ne": [{"z": "in"}]}),
        json!({"e": "the", "s": "the", "t": "the", "n": 3, "b": true}),
        json!({"e": "dog", "s": "dog", "t": "dog", "k": "dog", "n": 4, "x": 16}),
    ];
    for (id, document) in documents.iter().enumerate() {
        items.put(&id.to_string(), document);
    }
    items.engine.refresh("items").unwrap();
    items
}

/// The hits of `query` as `id:score`.
fn hits(items: &Items, query: &Value) -> String {
    let found = items
        .search(&json!({"query": query, "sort": ["_score", {"n": "asc"}]}))
        .unwrap();
    let hits = found.hits.iter().map(|hit| {
        let score = hit["_score"].as_f64().unwrap();
        format!("{}:{score:.3}", hit["_id"].as_str().unwrap())
    });
    hits.collect::<Vec<_>>().join(" ")
}

/// A `*` is the documents that have a field, and a clause alone is not counted.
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
fn stars_and_counted_clauses(items: &Items, #[case] query: Value, #[case] expected: &str) {
    assert_eq!(hits(items, &query), expected);
}

/// A pattern, and a metadata field that every document has.
#[rstest]
#[case::start(json!({"exists": {"field": "o*"}}), "0:1.000 1:1.000")]
#[case::in_an_object(json!({"exists": {"field": "o.*", "boost": 2}}), "0:2.000 1:2.000")]
#[case::end(json!({"exists": {"field": "*q"}}), "1:1.000")]
#[case::one_field(json!({"exists": {"field": "k*"}}), "0:1.000 1:1.000 4:1.000")]
#[case::alias(json!({"exists": {"field": "a*"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::no_field(json!({"exists": {"field": "zz*"}}), "")]
#[case::id(json!({"exists": {"field": "_id"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::index(json!({"exists": {"field": "_index"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::version(json!({"exists": {"field": "_v*"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::metadata_end(json!({"exists": {"field": "*_id"}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::nested(json!({"nested": {"path": "ne", "query": {"exists": {"field": "ne.*"}}}}), "2:1.000")]
#[case::nested_end(json!({"nested": {"path": "ne", "query": {"exists": {"field": "*z"}}}}), "2:1.000")]
fn patterns_of_exists(items: &Items, #[case] query: Value, #[case] expected: &str) {
    assert_eq!(hits(items, &query), expected);
}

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
fn words_of_an_analyzer_on_values(items: &Items, #[case] query: Value, #[case] expected: &str) {
    assert_eq!(hits(items, &query), expected);
}

/// Each of these is read, and changes nothing here.
#[rstest]
#[case::fuzzy(json!({"fuzziness": 1, "fuzzy_max_expansions": 9, "fuzzy_prefix_length": 1, "fuzzy_transpositions": false}))]
#[case::wildcards(json!({"analyze_wildcard": true, "enable_position_increments": true}))]
#[case::states(json!({"max_determinized_states": 5}))]
#[case::suffix(json!({"_name": "x", "quote_field_suffix": "y"}))]
#[case::escape(json!({"escape": false}))]
fn parameters_of_query_string(items: &Items, #[case] parameters: Value) {
    let mut query = json!({"query": "fox", "fields": ["k"]});
    let given = parameters.as_object().unwrap().clone();
    query.as_object_mut().unwrap().extend(given);
    assert_eq!(
        hits(items, &json!({"query_string": query})),
        hits(items, &json!({"term": {"k": "fox"}}))
    );
}

#[test]
fn a_regular_expression_may_have_no_states() {
    let query = r#"{"regexp": {"k": {"value": "a", "max_determinized_states": 0, "_name": "x"}}}"#;
    let node = crate::json_tree::parse(query).unwrap();
    assert!(crate::search::query::parse(&node).is_ok());
}

/// As Java reads them.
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
fn texts_of_numbers(items: &Items, #[case] query: Value, #[case] expected: &str) {
    assert_eq!(hits(items, &query), expected);
}

#[rstest]
#[case::wild_field(json!({"query_string": {"query": "e*:fox", "fields": ["e"]}}), "Failed to parse query [e*:fox]")]
#[case::any_letter_field(json!({"query_string": {"query": "?:fox", "fields": ["e"]}}), "Failed to parse query [?:fox]")]
#[case::word_of_several(json!({"match": {"n": {"query": "fox 1", "analyzer": "standard"}}}), "failed to create query: For input string: \"fox\"")]
#[case::two_points(json!({"term": {"n": "1.2.3"}}), "failed to create query: multiple points")]
#[case::empty(json!({"term": {"n": ""}}), "failed to create query: empty String")]
#[case::nan(json!({"term": {"x": "NaN"}}), "failed to create query: [double] supports only finite values, but got [NaN]")]
#[case::infinite(json!({"term": {"x": "Infinity"}}), "failed to create query: [double] supports only finite values, but got [Infinity]")]
#[case::half(json!({"range": {"n": {"gte": "x"}}}), "failed to create query: For input string: \"x\"")]
#[case::nan_on_whole_numbers(json!({"term": {"n": "NaN"}}), "failed to create query: For input string: \"NaN\"")]
#[case::nan_scaled(json!({"term": {"c": "NaN"}}), "failed to create query: For input string: \"NaN\"")]
fn refused_texts(items: &Items, #[case] query: Value, #[case] reason: &str) {
    let error = items.search(&json!({"query": query})).unwrap_err();
    let cause = error.detail.unwrap().cause.unwrap();
    assert_eq!(cause.reason, reason);
}

#[rstest]
#[case::none(json!({}), true)]
#[case::one(json!({"a": {"script": "1"}}), true)]
#[case::no_script(json!({"a": {}}), false)]
#[case::no_object(json!([]), false)]
fn fields_made_by_scripts_are_read(items: &Items, #[case] fields: Value, #[case] is_taken: bool) {
    let searched = items.search(&json!({ "script_fields": fields }));
    assert_eq!(searched.is_ok(), is_taken);
}
