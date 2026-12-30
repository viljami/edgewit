//! Every place a request may name a field in is given its target's name, and `_index` the name of the index.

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

fn meta(mappings: Mappings) -> IndexMeta {
    IndexMeta {
        mappings,
        ..IndexMeta::new("logs").unwrap()
    }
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
    assert_eq!(*query(&asked.query, &mappings(), None), expected.query);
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
    assert_eq!(*aggs(&asked, &meta(mappings())), *expected);
}

/// No column has `_index`: every document is missing it, and gets the name instead.
#[rstest]
#[case::metric(json!({"cardinality": {"field": "_index", "missing": "x"}}))]
#[case::composite(json!({"composite": {"sources": [{"s": {"terms": {"field": "_index"}}}]}}))]
#[case::weight(json!({"weighted_avg": {"value": {"field": "n"}, "weight": {"field": "_index"}}}))]
#[case::below(json!({"terms": {"field": "k"}, "aggs": {"m": {"terms": {"field": "_index"}}}}))]
fn an_aggregation_on_the_index_reads_its_name(#[case] body: Value) {
    let asked = request(&json!({"aggs": {"x": body}})).aggs.unwrap();
    let places = format!("{asked:?}").matches("Some(\"_index\")").count();
    let plain = Mappings::parse(&json!({"properties": {"n": {"type": "long"}}})).unwrap();

    let named = format!("{:?}", aggs(&asked, &meta(plain)));

    assert_ne!(places, 0);
    assert_eq!(named.matches("Some(\"_index\")").count(), places, "{named}");
    let named = named.matches("Some(String(\"logs\"))").count();
    assert_eq!(named, places);
}

#[test]
fn a_query_on_the_index_becomes_what_it_is_there() {
    let meta = meta(Mappings::default());
    let names = Some(Names::of(&meta));
    let of = |body: Value| request(&json!({"query": body})).query;
    let asked = of(json!({"bool": {
        "must": [{"term": {"_index": "logs"}}],
        "must_not": [{"term": {"_index": "other"}}],
        "filter": [{"term": {"_id": "1"}}, {"prefix": {"_id": "1"}}, {"term": {"k": "x"}}],
    }}));

    assert_eq!(
        *query(&asked, &meta.mappings, names),
        of(json!({"bool": {
            "must": [{"match_all": {}}],
            "must_not": [{"match_none": {}}],
            // The second is refused once it is compiled.
            "filter": [{"ids": {"values": ["1"]}}, {"prefix": {"_id": "1"}}, {"term": {"k": "x"}}],
        }}))
    );
    assert_eq!(*query(&asked, &meta.mappings, None), asked);
}

#[test]
fn nothing_is_copied_without_an_alias() {
    let asked =
        request(&json!({"query": {"term": {"k": "x"}}, "aggs": {"x": {"sum": {"field": "n"}}}}));
    let meta = meta(Mappings::parse(&json!({"properties": {"k": {"type": "keyword"}}})).unwrap());
    let names = Some(Names::of(&meta));
    assert!(matches!(
        query(&asked.query, &meta.mappings, names),
        Cow::Borrowed(_)
    ));
    assert!(matches!(
        aggs(&asked.aggs.unwrap(), &meta),
        Cow::Borrowed(_)
    ));
}
