//! Every place a request may name a field in is given its target's name.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{json_tree, search::request};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "t": {"type": "text"},
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "g": {"type": "geo_point"},
        "o": {"type": "nested", "properties": {"k": {"type": "keyword"}, "ak": {"type": "alias", "path": "o.k"}}},
        "at": {"type": "alias", "path": "t"},
        "ak": {"type": "alias", "path": "k"},
        "an": {"type": "alias", "path": "n"},
        "ag": {"type": "alias", "path": "g"},
    }}))
    .unwrap()
}

fn request(body: &Value) -> request::SearchRequest {
    let node = json_tree::parse(&body.to_string()).unwrap();
    request::search(Some(&node), None, None).unwrap()
}

/// `body` with the names of the aliases replaced in its text.
fn by_target(body: &Value) -> Value {
    let mut text = body.to_string();
    for (alias, target) in [
        ("o.ak", "o.k"),
        ("at", "t"),
        ("ak", "k"),
        ("an", "n"),
        ("ag", "g"),
    ] {
        text = text.replace(&format!("\"{alias}\""), &format!("\"{target}\""));
    }
    serde_json::from_str(&text).unwrap()
}

#[rstest]
#[case::term(json!({"term": {"ak": "x"}}))]
#[case::terms(json!({"terms": {"ak": ["x"]}}))]
#[case::range(json!({"range": {"an": {"gt": 1}}}))]
#[case::exists(json!({"exists": {"field": "ak"}}))]
#[case::geo(json!({"geo_distance": {"distance": "1km", "ag": "1,2"}}))]
#[case::matches(json!({"match": {"at": "x"}}))]
#[case::phrase(json!({"match_phrase": {"at": "x y"}}))]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"at": "x y"}}))]
#[case::pattern(json!({"prefix": {"ak": "x"}}))]
#[case::fuzzy(json!({"fuzzy": {"ak": "x"}}))]
#[case::must(json!({"bool": {"must": [{"term": {"ak": "x"}}]}}))]
#[case::should(json!({"bool": {"should": [{"term": {"ak": "x"}}]}}))]
#[case::must_not(json!({"bool": {"must_not": [{"term": {"ak": "x"}}]}}))]
#[case::filter(json!({"bool": {"filter": [{"term": {"ak": "x"}}]}}))]
#[case::dis_max(json!({"dis_max": {"queries": [{"term": {"ak": "x"}}]}}))]
#[case::constant(json!({"constant_score": {"filter": {"term": {"ak": "x"}}}}))]
#[case::nested(json!({"nested": {"path": "o", "query": {"term": {"o.ak": "x"}}}}))]
#[case::boosting(json!({"boosting": {"positive": {"term": {"ak": "x"}}, "negative": {"term": {"an": 1}}, "negative_boost": 0.5}}))]
#[case::field_value(json!({"function_score": {"query": {"term": {"ak": "x"}}, "field_value_factor": {"field": "an"}}}))]
#[case::decay(json!({"function_score": {"functions": [{"filter": {"term": {"ak": "x"}}, "gauss": {"an": {"origin": 1, "scale": 2}}}]}}))]
#[case::random(json!({"function_score": {"random_score": {"seed": 1, "field": "an"}}}))]
fn queries_name_the_target(#[case] body: Value) {
    let asked = request(&json!({"query": body}));
    let expected = request(&json!({"query": by_target(&body)}));
    assert_ne!(asked.query, expected.query);
    assert_eq!(*query(&asked.query, &mappings()), expected.query);
}

#[rstest]
#[case::metric(json!({"sum": {"field": "an"}}))]
#[case::weighted(json!({"weighted_avg": {"value": {"field": "an"}, "weight": {"field": "an"}}}))]
#[case::composite(json!({"composite": {"sources": [{"s": {"terms": {"field": "ak"}}}]}}))]
#[case::multi_terms(json!({"multi_terms": {"terms": [{"field": "ak"}, {"field": "an"}]}}))]
#[case::below(json!({"terms": {"field": "k"}, "aggs": {"m": {"max": {"field": "an"}}}}))]
fn aggregations_name_the_target(#[case] body: Value) {
    let asked = request(&json!({"aggs": {"x": body}})).aggs.unwrap();
    let expected = request(&json!({"aggs": {"x": by_target(&body)}}))
        .aggs
        .unwrap();
    assert_ne!(asked, expected);
    assert_eq!(*aggs(&asked, &mappings()), *expected);
}

#[test]
fn nothing_is_copied_without_an_alias() {
    let asked =
        request(&json!({"query": {"term": {"k": "x"}}, "aggs": {"x": {"sum": {"field": "n"}}}}));
    let mappings = Mappings::parse(&json!({"properties": {"k": {"type": "keyword"}}})).unwrap();
    assert!(matches!(query(&asked.query, &mappings), Cow::Borrowed(_)));
    assert!(matches!(
        aggs(&asked.aggs.unwrap(), &mappings),
        Cow::Borrowed(_)
    ));
}
