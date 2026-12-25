//! Functions score the values of objects from columns as they do from `_source` (ADR 0280).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{
    Index,
    by_object::{Dice, scores_from_columns, told},
    columns::some,
    index,
    patterns::same,
};
use crate::restrict::Restriction;

/// Objects with a number and, in most, a word, dates and a place.
#[fixture]
fn random() -> Index {
    let mut dice = Dice(23);
    let words = [json!("red"), json!("rod"), json!("oak")];
    let dates = [
        json!("2026-01-01"),
        json!("2026-01-05"),
        json!("2026-02-01"),
    ];
    let places = [json!("60.1,24.9"), json!("61.5,23.8"), json!("65.0,25.5")];
    let documents = (0..150).map(|number| {
        let count = if number == 9 { 70 } else { dice.roll(5) };
        let objects = (0..count).map(|_| {
            let (k, x) = (some(&mut dice, &words), some(&mut dice, &words));
            let (d, g) = (some(&mut dice, &dates), places[dice.roll(3)].clone());
            json!({"p": dice.roll(9), "k": k, "x": x, "d": d, "g": g})
        });
        let objects: Vec<Value> = objects.collect();
        json!({ "n": number, "c": objects })
    });
    let documents: Vec<Value> = documents.collect();
    index(&documents)
}

#[rstest]
#[case::weight(json!({"weight": 3}))]
#[case::number(json!({"field_value_factor": {"field": "c.p", "factor": 1.5, "modifier": "ln1p"}}))]
#[case::number_that_most_have(json!({"field_value_factor": {"field": "c.d", "missing": 2}, "boost_mode": "sum"}))]
#[case::no_field(json!({"field_value_factor": {"field": "c.none", "missing": 2}}))]
#[case::near_a_number(json!({"gauss": {"c.p": {"origin": 3, "scale": 2}}, "boost_mode": "replace"}))]
#[case::near_a_date(json!({"exp": {"c.d": {"origin": "2026-01-01", "scale": "3d"}}}))]
#[case::near_a_place(json!({"linear": {"c.g": {"origin": "60.2,24.9", "scale": "300km"}}}))]
#[case::by_chance(json!({"random_score": {"seed": 7, "field": "c.p"}}))]
#[case::several(json!({"functions": [
    {"filter": {"term": {"c.k": "red"}}, "weight": 4},
    {"filter": {"prefix": {"c.k": "r"}}, "field_value_factor": {"field": "c.p"}, "weight": 0.5},
    {"filter": {"match_all": {}}, "weight": 1.5},
], "score_mode": "avg", "max_boost": 3, "boost": 2}))]
#[case::the_first(json!({"functions": [{"filter": {"match": {"c.x": "oak"}}, "weight": 4}, {"weight": 2}], "score_mode": "first"}))]
#[case::none(json!({}))]
fn functions_score_the_values_of_objects(random: Index, #[case] functions: Value) {
    for query in [
        json!({"match_all": {}}),
        json!({"match": {"c.x": "red oak"}}),
        json!({"bool": {"must": [{"range": {"c.p": {"gte": 4}}}, {"match": {"c.x": "oak"}}]}}),
    ] {
        let mut scored = functions.clone();
        scored["query"] = query;
        let query = json!({ "function_score": scored });
        same(&random, &query);
        same(
            &random,
            &json!({"bool": {"should": [query, {"term": {"c.k": "red"}}]}}),
        );
        // The document with the most objects is the only one that may be read.
        assert!(scores_from_columns(&random, &query).unwrap().1 <= 1);
    }
}

/// Documents that do not tell which value is whose are read.
#[test]
fn values_beside_the_objects_are_not_taken_for_theirs() {
    let index = index(&[
        json!({"c.p": 1, "c": [{"p": 2}, {}]}),
        json!({"c": [{"p": 3}, {"p": 5}]}),
    ]);
    let factor = json!({"field": "c.p", "missing": 7});
    let query = json!({"function_score": {"field_value_factor": factor}});
    let nested = json!({"path": "c", "query": query, "score_mode": "max"});
    let body = json!({"query": {"nested": nested}, "sort": ["_doc"], "track_scores": true});
    let hits = index.search(&body, Restriction::default()).hits;
    let scores: Vec<Option<f64>> = hits.iter().map(|hit| hit["_score"].as_f64()).collect();
    assert_eq!(scores, [Some(7.0), Some(5.0)]);
}

/// Functions that read more than values of the objects are left to `_source`.
#[rstest]
#[case::least(json!({"weight": 2, "min_score": 1}))]
#[case::another_field(json!({"field_value_factor": {"field": "n", "missing": 1}}))]
#[case::by_id(json!({"random_score": {"seed": 7}}))]
#[case::no_numbers(json!({"field_value_factor": {"field": "c.k"}}))]
fn others_are_read(random: Index, #[case] functions: Value) {
    assert_eq!(
        scores_from_columns(&random, &json!({"function_score": functions})),
        None
    );
}

/// The filter of a function says which objects it is for, and an average goes by the weights.
#[rstest]
#[case::filter(json!({"functions": [{"filter": {"term": {"c.k": "red"}}, "weight": 4}]}), [4.0, 1.0, 4.0])]
#[case::average(json!({"functions": [
    {"filter": {"term": {"c.k": "red"}}, "weight": 4},
    {"field_value_factor": {"field": "c.p"}, "weight": 2},
], "score_mode": "avg"}), [1.0, 3.0, 1.5])]
#[case::sum(json!({"functions": [
    {"filter": {"term": {"c.k": "red"}}, "weight": 4},
    {"filter": {"match_all": {}}, "field_value_factor": {"field": "c.p"}},
], "score_mode": "sum"}), [5.0, 3.0, 6.5])]
fn functions_have_filters_and_weights(#[case] functions: Value, #[case] expected: [f64; 3]) {
    let index = index(&[
        json!({"c": [{"k": "red", "p": 1}]}),
        json!({"c": [{"k": "oak", "p": 3}]}),
        json!({"c": [{"k": "red", "p": 2}, {"k": "red", "p": 3}]}),
    ]);
    let query = json!({"nested": {"path": "c", "query": {"function_score": functions}}});
    let body = json!({"query": query, "sort": ["_doc"], "track_scores": true});
    let hits = index.search(&body, Restriction::default()).hits;
    let scores: Vec<Option<f64>> = hits.iter().map(|hit| hit["_score"].as_f64()).collect();
    assert_eq!(scores, expected.map(Some));
}

/// What scores without a function too.
#[rstest]
#[case::near_a_word(json!({"fuzzy": {"c.x": "red"}}), true)]
#[case::near_a_word_alike(json!({"fuzzy": {"c.x": {"value": "red", "rewrite": "constant_score"}}}), true)]
#[case::start_of_a_word(json!({"prefix": {"c.x": "r"}}), true)]
#[case::start_of_a_last_word(json!({"match_phrase_prefix": {"c.x": "r"}}), true)]
#[case::near_a_keyword(json!({"fuzzy": {"c.k": "red"}}), false)]
fn columns_score(random: Index, #[case] query: Value, #[case] expected: bool) {
    let query = json!({"bool": {"must": [query, {"range": {"c.p": {"gte": 2}}}]}});
    assert_eq!(scores_from_columns(&random, &query).is_some(), expected);
}

/// A pattern stands for 1,024 words at most.
#[rstest]
#[case::as_many(1024, Some((1, 0)))]
#[case::too_many(1025, None)]
fn patterns_find_so_many_words(#[case] count: usize, #[case] expected: Option<(usize, usize)>) {
    let words: Vec<String> = (0..count).map(|n| format!("w{n}")).collect();
    let index = index(&[json!({"c": [{"x": words.join(" ")}]})]);
    let query = json!({"bool": {"filter": [{"prefix": {"c.x": "w"}}]}});
    assert_eq!(told(&index, &query), expected);
}
