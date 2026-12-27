//! Which words are kept with a saved query, and which a document has.

use rstest::rstest;
use serde_json::{Value, json};

use super::{ANY, LONGEST, MOST, number, of, words_of};
use crate::{create_body::CreateBody, fields, mapping::Mappings};

/// `s` knows `crimson` for `red`.
fn mappings() -> Mappings {
    let body = json!({
        "settings": {"analysis": {
            "filter": {"same": {"type": "synonym", "synonyms": ["red, crimson"]}},
            "analyzer": {"colors": {"tokenizer": "standard", "filter": ["lowercase", "same"]}},
        }},
        "mappings": {"properties": {
            "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
            "u": {"type": "text"}, "e": {"type": "text", "analyzer": "english"}, "s": {"type": "text", "analyzer": "colors"},
            "k": {"type": "keyword"}, "v": {"type": "version"}, "n": {"type": "integer"}, "f": {"type": "float"}, "b": {"type": "boolean"},
            "ip": {"type": "ip"}, "al": {"type": "alias", "path": "k"}, "p": {"type": "search_as_you_type"},
            "o": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
        }},
    });
    CreateBody::parse(body.to_string().as_bytes())
        .unwrap()
        .mappings
}

/// The words of `query`, a field and its value written `k=a`.
fn kept(query: &Value) -> Vec<String> {
    let words = words_of(query, &mappings()).0.into_iter();
    words
        .map(|word| {
            if word == ANY {
                "any".to_owned()
            } else {
                word.replace('\0', "=")
            }
        })
        .collect()
}

fn term(value: &str) -> Value {
    json!({"term": {"k": value}})
}

#[rstest]
#[case::term(term("a"), &["k=a"])]
#[case::terms(json!({"terms": {"k": ["b", "a", "b"]}}), &["k=a", "k=b"])]
#[case::no_terms(json!({"terms": {"k": []}}), &["any"])]
#[case::alias(json!({"term": {"al": "a"}}), &["k=a"])]
#[case::number(json!({"term": {"n": 5}}), &["n=5"])]
#[case::number_in_a_string(json!({"term": {"n": "5"}}), &["any"])]
#[case::fraction(json!({"term": {"f": 5}}), &["any"])]
#[case::flag(json!({"term": {"b": true}}), &["b=true"])]
#[case::address(json!({"term": {"ip": "10.0.0.0/8"}}), &["any"])]
#[case::id(json!({"term": {"_id": "a"}}), &["any"])]
#[case::least_terms(json!({"terms_set": {"k": {"terms": ["a", "b"], "minimum_should_match_script": {"source": "1"}}}}), &["k=a", "k=b"])]
#[case::text_term(json!({"term": {"t": "Fox"}}), &["t=Fox"])]
#[case::words(json!({"match": {"t": "Red FOX"}}), &["t=fox", "t=red"])]
#[case::every_word(json!({"match": {"t": {"query": "a reddish fox", "operator": "and"}}}), &["t=reddish"])]
#[case::stemmed(json!({"match": {"e": "the foxes"}}), &["e=fox"])]
#[case::own_analyzer(json!({"match": {"t": {"query": "Red FOX", "analyzer": "keyword"}}}), &["t=Red FOX"])]
#[case::no_words(json!({"match": {"e": "the"}}), &["any"])]
#[case::word_of_a_keyword(json!({"match": {"k": "Red FOX"}}), &["k=Red FOX"])]
#[case::like_words(json!({"match": {"t": {"query": "fox", "fuzziness": 1}}}), &["any"])]
#[case::started(json!({"match_bool_prefix": {"t": "fo"}}), &["any"])]
#[case::phrase(json!({"match_phrase": {"t": "yellow fox"}}), &["t=yellow"])]
#[case::analyzed_for_a_keyword(json!({"match": {"k": {"query": "red fox", "analyzer": "standard"}}}), &["k=fox", "k=red"])]
#[case::phrase_of_a_keyword(json!({"match_phrase": {"k": "red fox"}}), &["k=red fox"])]
#[case::analyzed_phrase_for_a_keyword(json!({"match_phrase": {"k": {"query": "red fox", "analyzer": "standard"}}}), &["any"])]
#[case::phrase_with_a_synonym(json!({"match_phrase": {"s": "red fox"}}), &["any"])]
#[case::typed_term(json!({"term": {"p": "fox"}}), &["any"])]
#[case::part_of_a_word(json!({"match": {"p": "fox"}}), &["any"])]
#[case::fields(json!({"multi_match": {"query": "fox", "fields": ["t", "k"]}}), &["k=fox", "t=fox"])]
#[case::text(json!({"query_string": {"query": "t:fox AND k:a"}}), &["t=fox"])]
#[case::fields_as_one(json!({"combined_fields": {"query": "Fox", "fields": ["t"]}}), &["t=fox"])]
#[case::any_word_in_any_field(json!({"combined_fields": {"query": "red fox", "fields": ["t", "u"]}}), &["t=fox", "t=red", "u=fox", "u=red"])]
#[case::fields_that_do_not_go_together(json!({"combined_fields": {"query": "fox", "fields": ["t", "k"]}}), &["any"])]
#[case::range(json!({"range": {"n": {"gte": 1}}}), &["any"])]
#[case::every(json!({"match_all": {}}), &["any"])]
#[case::constant(json!({"constant_score": {"filter": term("a")}}), &["k=a"])]
#[case::best(json!({"dis_max": {"queries": [term("a"), term("b")]}}), &["k=a", "k=b"])]
#[case::best_of_any(json!({"dis_max": {"queries": [term("a"), {"match_all": {}}]}}), &["any"])]
#[case::lowered(json!({"boosting": {"positive": term("a"), "negative": term("b"), "negative_boost": 0.5}}), &["k=a"])]
#[case::scored(json!({"function_score": {"query": term("a"), "weight": 2}}), &["k=a"])]
#[case::object(json!({"nested": {"path": "o", "query": {"term": {"o.k": "a"}}}}), &["o.k=a"])]
fn a_query_needs(#[case] query: Value, #[case] words: &[&str]) {
    assert_eq!(kept(&query), words);
}

#[rstest]
#[case::the_fewest_words(json!({"must": [{"terms": {"k": ["a", "b"]}}, {"term": {"n": 5}}]}), &["n=5"])]
#[case::the_longest_word(json!({"must": [term("a")], "filter": [term("abc"), term("ab")]}), &["k=abc"])]
#[case::what_it_can_tell(json!({"must": [{"match_all": {}}], "filter": [term("a")]}), &["k=a"])]
#[case::one_of_some(json!({"should": [term("a"), term("b")]}), &["k=a", "k=b"])]
#[case::one_of_some_or_any(json!({"should": [term("a"), {"match_all": {}}]}), &["any"])]
#[case::none_of_some(json!({"should": [term("a")], "minimum_should_match": 0}), &["any"])]
#[case::beside_a_filter(json!({"should": [term("abc")], "filter": [term("a")]}), &["k=a"])]
#[case::least_beside_a_filter(json!({"should": [term("abc")], "filter": [term("a")], "minimum_should_match": 1}), &["k=abc"])]
#[case::must_not(json!({"must_not": [term("a")]}), &["any"])]
#[case::empty(json!({}), &["any"])]
fn a_bool_needs(#[case] clauses: Value, #[case] words: &[&str]) {
    assert_eq!(kept(&json!({ "bool": clauses })), words);
}

/// The words that a document must all have, of the fields `k` and `t` and the letters of the queries below.
fn all_needed(query: &Value) -> Vec<String> {
    let (_, numbers) = words_of(query, &mappings());
    let words = [
        "k=a",
        "k=b",
        "k=red fox",
        "t=red",
        "t=fox",
        "s=red",
        "s=fox",
        "s=crimson",
        "o.k=a",
    ];
    let known = words.map(|word| (number(&word.replace('=', "\0")), word));
    let name = |wanted: i64| {
        let found = known.iter().find(|(number, _)| *number == wanted);
        found.map_or_else(|| wanted.to_string(), |(_, word)| (*word).to_owned())
    };
    let mut found: Vec<_> = numbers.into_iter().map(name).collect();
    found.sort_unstable();
    found
}

#[rstest]
#[case::term(term("a"), &["k=a"])]
#[case::one_of_one(json!({"terms": {"k": ["a"]}}), &["k=a"])]
#[case::one_of_two(json!({"terms": {"k": ["a", "b"]}}), &[])]
#[case::one_word(json!({"match": {"t": "red"}}), &["t=red"])]
#[case::either_word(json!({"match": {"t": "red fox"}}), &[])]
#[case::both_words(json!({"match": {"t": {"query": "red fox", "operator": "and"}}}), &["t=fox", "t=red"])]
#[case::both_or_like_them(json!({"match": {"t": {"query": "red fox", "operator": "and", "fuzziness": 1}}}), &[])]
#[case::both_or_the_start(json!({"match_bool_prefix": {"t": {"query": "red fox", "operator": "and"}}}), &["t=red"])]
#[case::a_synonym(json!({"match": {"s": {"query": "red fox", "operator": "and"}}}), &["s=fox"])]
#[case::phrase(json!({"match_phrase": {"t": "red fox"}}), &["t=fox", "t=red"])]
#[case::phrase_with_a_synonym(json!({"match_phrase": {"s": "red fox"}}), &[])]
#[case::phrase_of_a_keyword(json!({"match_phrase": {"k": "red fox"}}), &["k=red fox"])]
#[case::clauses(
    json!({"bool": {"must": [term("a")], "filter": [{"match": {"t": "red"}}], "should": [{"match": {"t": "fox"}}], "must_not": [term("b")]}}),
    &["k=a", "t=red"]
)]
#[case::constant(json!({"constant_score": {"filter": term("a")}}), &["k=a"])]
#[case::lowered(json!({"boosting": {"positive": term("a"), "negative": term("b"), "negative_boost": 0.5}}), &["k=a"])]
#[case::scored(json!({"function_score": {"query": term("a"), "weight": 2}}), &["k=a"])]
#[case::object(json!({"nested": {"path": "o", "query": {"term": {"o.k": "a"}}}}), &["o.k=a"])]
#[case::text(json!({"query_string": {"query": "t:fox AND k:a"}}), &["k=a", "t=fox"])]
#[case::best(json!({"dis_max": {"queries": [term("a"), term("b")]}}), &[])]
#[case::any(json!({"match_all": {}}), &[])]
fn a_query_needs_all_of(#[case] query: Value, #[case] words: &[&str]) {
    assert_eq!(all_needed(&query), words);
}

#[test]
fn only_so_many_numbers_are_kept() {
    let words: Vec<_> = (0..40).map(|word| word.to_string()).collect();
    let query = json!({"match_phrase": {"t": words.join(" ")}});
    assert_eq!(words_of(&query, &mappings()).1.len(), MOST);
}

/// The index would drop it, and with it the query.
#[test]
fn a_very_long_word_is_not_kept() {
    let of = |length| kept(&term(&"a".repeat(length)));
    assert_eq!(
        of(LONGEST - 2),
        ["k=".to_owned() + &"a".repeat(LONGEST - 2)]
    );
    assert_eq!(of(LONGEST - 1), ["any"]);
}

#[test]
fn a_document_has_the_words_of_its_values() {
    let source = json!({
        "t": "Red fox", "e": "the foxes", "k": ["a", "b"], "n": "5", "f": 1.5, "b": true, "o": [{"k": "c"}],
        "v": "1.0.0-RC",
    });
    let values = fields::indexed(&mappings(), "1", &source.to_string());
    let words = values.iter().flat_map(|(path, value)| of(path, value));
    let mut words: Vec<_> = words.map(|word| word.replace('\0', "=")).collect();
    words.sort_unstable();
    assert_eq!(
        words,
        [
            "b=true",
            "e=fox",
            "k=a",
            "k=b",
            "n=5",
            "o.k=c",
            "t.raw=Red fox",
            "t=fox",
            "t=red",
            "v=1.0.0-RC"
        ]
    );
}
