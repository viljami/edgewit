//! Patterns on keywords and queries that stand for others find and score from columns what reading `_source` does
//! (ADR 0279).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{
    Index,
    by_object::{Dice, found, told},
    columns::some,
    index,
};
/// Columns find and score for `query` what reading the objects does, to the last digits.
pub(super) fn same(index: &Index, query: &Value) {
    // Its score, by a query that is left to `_source`.
    let read = json!({"function_score": {"query": query, "min_score": 0}});
    assert_eq!(told(index, &read), None);
    let told = found(index, query, "sum");
    let read = found(index, &read, "sum");
    assert_eq!(told.len(), read.len());
    for ((id, score), (other, expected)) in told.iter().zip(&read) {
        assert_eq!(id, other);
        let difference = (score - expected).abs();
        assert!(difference <= expected * 2.5e-7, "{score} is not {expected}");
    }
}

/// Objects with no value of a field, one or two; one document has more than are told apart by bits.
#[fixture]
fn random() -> Index {
    let mut dice = Dice(11);
    let words = [json!("red"), json!("rod"), json!("Reed"), json!("oak")];
    let numbers = [json!(1), json!(2), json!(3)];
    let documents = (0..200).map(|number| {
        let count = if number == 9 { 70 } else { dice.roll(5) };
        let objects = (0..count).map(|_| {
            let (k, p) = (some(&mut dice, &words), some(&mut dice, &numbers));
            json!({"k": k, "p": p, "x": some(&mut dice, &words)})
        });
        let objects: Vec<Value> = objects.collect();
        json!({ "n": number, "c": objects })
    });
    let documents: Vec<Value> = documents.collect();
    index(&documents)
}

#[rstest]
#[case::prefix(json!({"prefix": {"c.k": {"value": "r", "boost": 2}}}))]
#[case::wildcard(json!({"wildcard": {"c.k": "*d"}}))]
#[case::regexp(json!({"regexp": {"c.k": "r[eo]d"}}))]
#[case::either_case(json!({"term": {"c.k": {"value": "RED", "case_insensitive": true}}}))]
#[case::unknown(json!({"prefix": {"c.k": "z"}}))]
#[case::value(json!({"match": {"c.k": {"query": "red", "boost": 3}}}))]
#[case::number(json!({"match": {"c.p": "2"}}))]
#[case::value_as_phrase(json!({"match_phrase": {"c.k": "rod"}}))]
#[case::no_number(json!({"match": {"c.p": {"query": "red", "lenient": true}}}))]
#[case::fields(json!({"multi_match": {"query": "red", "fields": ["c.k^2", "c.x"]}}))]
#[case::fields_added_up(json!({"multi_match": {"query": "red oak", "type": "most_fields", "fields": ["c.k", "c.x"]}}))]
#[case::one_field(json!({"multi_match": {"query": "red oak", "fields": ["c.x"]}}))]
#[case::no_field(json!({"multi_match": {"query": "red", "fields": ["c.none*"]}}))]
#[case::text(json!({"query_string": {"query": "c.k:r* AND NOT c.p:>2"}}))]
#[case::words(json!({"simple_query_string": {"query": "red | oak", "fields": ["c.x"]}}))]
#[case::none(json!({"match_none": {}}))]
#[case::nothing(json!({"ids": {"values": []}}))]
#[case::words_of_a_text(json!({"prefix": {"c.x": {"value": "r", "boost": 2}}}))]
#[case::words_like(json!({"wildcard": {"c.x": "*e*d"}}))]
#[case::no_word(json!({"regexp": {"c.x": "z.*"}}))]
#[case::phrase_of_a_text(json!({"match_phrase_prefix": {"c.x": "r"}}))]
#[case::near_a_word_leniently(json!({"match": {"c.x": {"query": "red", "fuzziness": 1, "lenient": true}}}))]
#[case::nearest_words(json!({"fuzzy": {"c.x": {"value": "red", "boost": 2}}}))]
#[case::nearest_words_alike(json!({"fuzzy": {"c.x": {"value": "red", "rewrite": "constant_score", "boost": 2}}}))]
#[case::near_a_word(json!({"constant_score": {"filter": {"fuzzy": {"c.x": "rod"}}}}))]
#[case::phrase_with_a_boost(json!({"match_phrase": {"c.k": {"query": "oak", "boost": 2}}}))]
#[case::phrase_of_no_number(json!({"multi_match": {"query": "red", "type": "phrase", "fields": ["c.p"], "lenient": true}}))]
#[case::lowered(json!({"boosting": {"positive": {"match": {"c.x": "red"}}, "negative": {"prefix": {"c.k": "r"}}, "negative_boost": 0.3, "boost": 2}}))]
#[case::best(json!({"dis_max": {"queries": [{"term": {"c.k": "red"}}, {"match": {"c.x": "red"}}, {"range": {"c.p": {"gte": 2, "boost": 3}}}], "tie_breaker": 0.3, "boost": 2}}))]
fn columns_tell_what_reading_does(
    random: Index,
    #[case] query: Value,
    #[values("alone", "beside")] place: &str,
) {
    let others = json!([{"range": {"c.p": {"lte": 2}}}, {"prefix": {"c.k": "o"}}]);
    let query = match place {
        "alone" => query,
        _ => json!({"bool": {"should": [query, {"bool": {"must": others}}]}}),
    };
    same(&random, &query);
    // The document with the most objects is the only one that may be read.
    assert!(told(&random, &query).unwrap().1 <= 1);
}

/// What finds objects only, the best words alone among them.
#[rstest]
#[case::near(json!({"fuzzy": {"c.k": "red"}}), (3, 0))]
#[case::nearest(json!({"fuzzy": {"c.k": {"value": "red", "rewrite": "top_terms_1"}}}), (2, 0))]
#[case::near_a_value(json!({"match": {"c.k": {"query": "red", "fuzziness": 1}}}), (3, 0))]
#[case::none_near(json!({"fuzzy": {"c.k": "lamp"}}), (0, 0))]
#[case::constant(json!({"constant_score": {"filter": {"query_string": {"query": "c.k:rad~1"}}}}), (3, 0))]
#[case::none(json!({"match_none": {}}), (0, 0))]
#[case::any_case(json!({"prefix": {"c.k": {"value": "RE", "case_insensitive": true}}}), (2, 0))]
fn no_source_is_read(#[case] query: Value, #[case] expected: (usize, usize)) {
    let index = index(&[
        json!({"c": [{"k": ["red", "oak"]}, {"p": 1}]}),
        json!({"c": [{"k": "rod"}]}),
        json!({"c": [{"k": "red"}, {"k": "rod"}]}),
        json!({"c": [{"k": "Oak"}]}),
    ]);
    let query = json!({"bool": {"filter": [query, {"match_all": {}}]}});
    assert_eq!(told(&index, &query), Some(expected));
}

/// What columns do not tell is read.
#[rstest]
#[case::no_number(json!({"match": {"c.p": "red"}}))]
#[case::start_of_a_number(json!({"prefix": {"c.p": "1"}}))]
#[case::ids(json!({"ids": {"values": ["1"]}}))]
#[case::the_first_words(json!({"prefix": {"c.k": {"value": "r", "rewrite": "top_terms_1"}}}))]
#[case::no_analyzer(json!({"multi_match": {"query": "red", "fields": ["c.k"], "analyzer": "none"}}))]
#[case::no_pattern(json!({"regexp": {"c.k": "r["}}))]
#[case::another_field(json!({"prefix": {"n": "r"}}))]
#[case::another_keyword(json!({"match": {"k": "r"}}))]
fn others_are_read(random: Index, #[case] query: Value) {
    assert_eq!(told(&random, &json!({"bool": {"filter": [query]}})), None);
}
