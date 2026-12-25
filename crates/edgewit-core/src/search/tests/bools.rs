//! What a `bool` finds and scores as a whole: its boosts, its minimum, and clauses that nothing can match.

use super::*;

/// Index `items` with three texts in `t`.
fn texts() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {"t": {"type": "text"}}})).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, text) in [("1", "red fox"), ("2", "red dog and a cat"), ("3", "fox")] {
        items.put(id, &json!({"t": text}));
    }
    items.engine.refresh("items").unwrap();
    items
}

/// The hits of `query` as id and score, sorted by id.
fn scores(items: &Items, query: &Value) -> Vec<(String, f64)> {
    let found = items.search(&json!({"query": query})).unwrap();
    let mut hits: Vec<(String, f64)> = found
        .hits
        .iter()
        .map(|hit| {
            let id = hit["_id"].as_str().unwrap().to_owned();
            (id, hit["_score"].as_f64().unwrap())
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    hits
}

fn red_fox(options: &Value) -> Value {
    let mut body = json!({"query": "red fox"});
    for (name, value) in options.as_object().unwrap() {
        body[name] = value.clone();
    }
    json!({"match": {"t": body}})
}

#[rstest]
#[case::around_a_match(red_fox(&json!({"boost": 3})), red_fox(&json!({})), 3.0)]
#[case::around_a_match_and_its_bool(
    json!({"bool": {"must": red_fox(&json!({"boost": 3})), "boost": 2}}),
    red_fox(&json!({})),
    6.0
)]
#[case::around_words_that_all_must_match(
    json!({"bool": {"should": red_fox(&json!({"operator": "and", "boost": 3})), "boost": 0.5}}),
    red_fox(&json!({"operator": "and"})),
    1.5
)]
#[case::around_a_repeated_word(
    json!({"match": {"t": {"query": "fox fox", "boost": 3}}}),
    json!({"match": {"t": "fox"}}),
    6.0
)]
#[case::around_one_word(
    json!({"bool": {"must": {"match": {"t": {"query": "fox", "boost": 3}}}, "boost": 2}}),
    json!({"match": {"t": "fox"}}),
    6.0
)]
#[case::around_a_clause_that_is_no_text(
    json!({"bool": {"must": {"exists": {"field": "t"}}, "boost": 2}}),
    json!({"exists": {"field": "t"}}),
    2.0
)]
#[case::around_several_clauses(
    json!({"bool": {"must": red_fox(&json!({})), "filter": red_fox(&json!({})), "boost": 2}}),
    red_fox(&json!({})),
    2.0
)]
fn boosts_multiply_the_score(#[case] boosted: Value, #[case] plain: Value, #[case] times: f64) {
    let items = texts();
    let (boosted, plain) = (scores(&items, &boosted), scores(&items, &plain));
    assert!(!plain.is_empty());
    assert_eq!(boosted.len(), plain.len());
    for ((id, score), (plain_id, plain_score)) in boosted.iter().zip(&plain) {
        assert_eq!(id, plain_id);
        assert!((score - plain_score * times).abs() < 1e-5, "{id}: {score}");
    }
}

/// OpenSearch 3.10.1's own scores.
#[test]
fn a_boosted_match_scores_like_opensearch() {
    let found = scores(&texts(), &red_fox(&json!({"boost": 3})));
    let expected = [("1", 1.427_859_2), ("2", 0.471_970_14), ("3", 0.861_075_34)];
    for ((id, score), (wanted, exact)) in found.iter().zip(expected) {
        assert_eq!(id, wanted);
        assert!((score - exact).abs() < 1e-6, "{id}: {score}");
    }
    assert_eq!(found.len(), 3);
}

/// The values of the `boost` lines in `explanation`.
fn boosts(explanation: &Value) -> Vec<f64> {
    let own = (explanation["description"] == "boost").then(|| explanation["value"].as_f64());
    let details = explanation["details"].as_array().into_iter().flatten();
    own.flatten()
        .into_iter()
        .chain(details.flat_map(boosts))
        .collect()
}

#[test]
fn an_explanation_multiplies_the_boost_of_a_match_with_the_count_of_each_word() {
    let match_twice = json!({"match": {"t": {"query": "red fox fox", "boost": 3}}});
    let body = json!({"query": match_twice, "explain": true, "size": 1});
    let found = texts().search(&body).unwrap();
    let shown = boosts(&found.hits[0]["_explanation"]);
    assert_eq!(shown, [3.0, 6.0]);
}

#[rstest]
#[case::nothing_asked(json!({}), &[("1", 1.0), ("2", 1.0), ("3", 1.0)])]
#[case::clauses_that_are_null(json!({"must": null, "filter": null}), &[("1", 1.0), ("2", 1.0), ("3", 1.0)])]
#[case::nothing_asked_with_a_boost(json!({"boost": 2}), &[("1", 2.0), ("2", 2.0), ("3", 2.0)])]
#[case::nothing_asked_with_a_minimum(
    json!({"minimum_should_match": 1}),
    &[("1", 1.0), ("2", 1.0), ("3", 1.0)]
)]
#[case::only_must_not(json!({"must_not": {"match": {"t": "dog"}}}), &[("1", 0.0), ("3", 0.0)])]
#[case::only_must_not_with_a_minimum(
    json!({"must_not": {"match": {"t": "dog"}}, "minimum_should_match": 1}),
    &[("1", 0.0), ("3", 0.0)]
)]
#[case::only_filter(json!({"filter": {"match": {"t": "red"}}}), &[("1", 0.0), ("2", 0.0)])]
#[case::a_minimum_without_should(
    json!({"filter": {"match": {"t": "red"}}, "minimum_should_match": 1}),
    &[]
)]
#[case::a_must_that_nothing_can_match(
    json!({"must": [
        {"match": {"t": "red"}},
        {"match": {"t": {"query": "red fox", "minimum_should_match": 3}}},
    ]}),
    &[]
)]
#[case::a_nested_lone_filter(
    json!({"filter": {"match": {"t": "red"}}, "must": {"bool": {"filter": {"match": {"t": "fox"}}}}}),
    &[("1", 0.0)]
)]
#[case::should_inside_a_filter(
    json!({"filter": {"bool": {"should": {"match": {"t": "dog"}}, "filter": {"match": {"t": "red"}}}}}),
    &[("1", 0.0), ("2", 0.0)]
)]
fn a_bool_scores_what_it_asks(#[case] bool: Value, #[case] expected: &[(&str, f64)]) {
    let found = scores(&texts(), &json!({"bool": bool}));
    let expected: Vec<(String, f64)> = expected
        .iter()
        .map(|&(id, score)| (id.to_owned(), score))
        .collect();
    assert_eq!(found, expected);
}
