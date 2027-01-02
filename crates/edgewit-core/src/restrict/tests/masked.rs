//! Aggregations and sorts of a masked keyword count, order and show its masks, never the real values.

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Mask, Masked, People, Restriction, people};
use crate::{catalog::IndexMeta, mapping::Mappings, shard::Change};

/// Masks `k`, `t` and some others. Shows a name that starts with an `a` as `y`, and the others as `x`: names share a mask, and the masks have
/// another order than the names.
#[derive(Debug)]
struct Initials;

impl Mask for Initials {
    fn masks(&self, path: &str) -> bool {
        ["k", "t", "w", "flat.k", "date", "o.m", "in.k"].contains(&path)
    }

    fn masks_in(&self, path: &str) -> bool {
        ["flat", "o", "in"].contains(&path)
    }

    fn mask(&self, path: &str, value: &str) -> Option<String> {
        let shown = if value.starts_with('a') { "y" } else { "x" };
        self.masks(path).then(|| shown.to_owned())
    }
}

/// Documents "0" to "5" in two segments, "3" with two names of one mask and "4" with none, and the restriction.
pub(super) fn named() -> (People, Restriction) {
    let people = people();
    let mut meta = IndexMeta::new("named").unwrap();
    let text = json!({"type": "text", "fields": {"raw": {"type": "keyword"}}});
    let properties = json!({
        "k": {"type": "keyword"}, "n": {"type": "long"}, "t": text, "flat": {"type": "flat_object"},
        "date": {"type": "date"}, "w": {"type": "text", "fielddata": true}, "o": {"properties": {"m": {"type": "long"}}},
        "in": {"type": "nested", "properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}},
    });
    meta.mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
    people.engine.catalog().create(meta).unwrap();
    let names = [
        json!("bea"),
        json!("ann"),
        json!("abe"),
        json!(["amy", "ann"]),
        Value::Null,
        json!("ben"),
    ];
    for (n, name) in names.iter().enumerate() {
        let id = n.to_string();
        let (_, shard) = people.engine.index_for("named", &id).unwrap();
        let source = json!({
            "k": name, "n": n, "t": name, "flat": {"k": "ann"}, "date": "2024-01-01", "o": {"m": 1},
            "in": [{"k": name, "n": n}, {"k": "zoe", "n": n + 1}],
        })
        .to_string();
        shard.write(&id, |_| Ok(Change::Index(source))).unwrap();
        if n == 2 {
            people.engine.refresh("named").unwrap();
        }
    }
    people.engine.refresh("named").unwrap();
    let masks = Some(Masked(Arc::new(Initials)));
    let restriction = Restriction {
        masks,
        ..Restriction::default()
    };
    (people, restriction)
}

/// The buckets as `[key, count]`.
pub(super) fn buckets(found: &Value) -> Value {
    let buckets = found["buckets"].as_array().unwrap().iter();
    buckets
        .map(|bucket| json!([bucket["key"], bucket["doc_count"]]))
        .collect()
}

#[rstest]
#[case::terms(json!({"terms": {"field": "k"}}), json!([["y", 3], ["x", 2]]))]
#[case::by_key(json!({"terms": {"field": "k", "order": {"_key": "asc"}}}), json!([["x", 2], ["y", 3]]))]
#[case::the_first(json!({"terms": {"field": "k", "size": 1}}), json!([["y", 3]]))]
#[case::missing(json!({"terms": {"field": "k", "missing": "none"}}), json!([["y", 3], ["x", 2], ["none", 1]]))]
#[case::the_masked_kept(json!({"terms": {"field": "k", "include": "x"}}), json!([["x", 2]]))]
#[case::no_real_name_kept(json!({"terms": {"field": "k", "include": ["ann"]}}), json!([]))]
#[case::no_real_name_left_out(json!({"terms": {"field": "k", "exclude": "a.*"}}), json!([["y", 3], ["x", 2]]))]
#[case::rare(json!({"rare_terms": {"field": "k", "max_doc_count": 2}}), json!([["x", 2]]))]
#[case::inside(json!({"filter": {"range": {"n": {"gte": 3}}}, "aggs": {"a": {"terms": {"field": "k"}}}}), json!([["x", 1], ["y", 1]]))]
#[case::pages(
    json!({"composite": {"sources": [{"s": {"terms": {"field": "k"}}}]}}),
    json!([[{"s": "x"}, 2], [{"s": "y"}, 3]])
)]
#[case::the_next_page(
    json!({"composite": {"after": {"s": "x"}, "sources": [{"s": {"terms": {"field": "k"}}}]}}),
    json!([[{"s": "y"}, 3]])
)]
#[case::multi(
    json!({"multi_terms": {"terms": [{"field": "k"}, {"field": "n"}], "size": 2}}),
    json!([[["x", 0], 1], [["x", 5], 1]])
)]
fn the_buckets_are_of_the_masks(#[case] aggregation: Value, #[case] expected: Value) {
    let (people, masked) = named();
    let body = json!({"size": 0, "aggs": {"a": aggregation}});

    let found = people.search_in("named", &body, masked);

    let found = &found.aggregations.unwrap()["a"];
    let found = found.get("a").unwrap_or(found);
    assert_eq!(buckets(found), expected, "{found}");
}

/// Also of the names that no document of the query has.
#[test]
fn empty_buckets_are_of_the_masks() {
    let (people, masked) = named();
    let body = json!({"size": 0, "query": {"term": {"n": 1}}, "aggs": {
        "a": {"terms": {"field": "k", "min_doc_count": 0}},
    }});

    let found = people.search_in("named", &body, masked);

    let found = &found.aggregations.unwrap()["a"];
    assert_eq!(buckets(found), json!([["y", 1], ["x", 0]]));
}

#[rstest]
#[case::cardinality(json!({"cardinality": {"field": "k"}}), "value", 2)]
#[case::missing(json!({"missing": {"field": "k"}}), "doc_count", 1)]
fn masks_are_counted(#[case] aggregation: Value, #[case] name: &str, #[case] expected: u64) {
    let (people, masked) = named();
    let body = json!({"size": 0, "aggs": {"a": aggregation}});

    let found = people.search_in("named", &body, masked);

    assert_eq!(found.aggregations.unwrap()["a"][name], expected);
}

/// Names of one mask are in the order of the next entry: the order of the names would tell about them.
#[rstest]
#[case::up(json!([{"k": "asc"}, {"n": "asc"}]), json!([]), &["0", "5", "1", "2", "3", "4"])]
#[case::down(json!([{"k": "desc"}, {"n": "asc"}]), json!([]), &["1", "2", "3", "0", "5", "4"])]
#[case::none_first(json!([{"k": {"missing": "_first"}}, {"n": "desc"}]), json!([]), &["4", "5", "0", "3", "2", "1"])]
#[case::after(json!([{"k": "asc"}, {"n": "asc"}]), json!(["y", 1]), &["2", "3", "4"])]
fn hits_sort_by_their_masks(#[case] sort: Value, #[case] after: Value, #[case] expected: &[&str]) {
    let (people, masked) = named();
    let mut body = json!({"sort": sort});
    if after != json!([]) {
        body["search_after"] = after;
    }

    let found = people.search_in("named", &body, masked);

    let ids: Vec<&Value> = found.hits.iter().map(|hit| &hit["_id"]).collect();
    assert_eq!(ids, expected);
    for hit in &found.hits {
        let expected = match hit["_id"].as_str().unwrap() {
            "4" => Value::Null,
            "0" | "5" => json!("x"),
            _ => json!("y"),
        };
        assert_eq!(hit["sort"][0], expected);
    }
}

/// The objects that the sort reads are chosen by a query, which sees no real value.
#[rstest]
#[case::all(json!({"path": "in"}), json!(["x", "x", "x", "x", "x", "x"]))]
#[case::some(json!({"path": "in", "filter": {"term": {"in.n": 1}}}), json!(["x", "y", null, null, null, null]))]
#[case::by_a_real_value(json!({"path": "in", "filter": {"term": {"in.k": "zoe"}}}), json!([null, null, null, null, null, null]))]
fn hits_sort_by_the_masks_in_their_objects(#[case] nested: Value, #[case] expected: Value) {
    let (people, masked) = named();
    let body = json!({"sort": [{"in.k": {"nested": nested}}]});

    let found = people.search_in("named", &body, masked);

    let sorted: Vec<&Value> = found.hits.iter().map(|hit| &hit["sort"][0]).collect();
    assert_eq!(json!(sorted), expected);
}

/// A query that found the documents of a real value would tell it, a guess at a time.
#[rstest]
#[case::term(json!({"term": {"k": "ann"}}))]
#[case::the_mask(json!({"term": {"k": "y"}}))]
#[case::terms(json!({"terms": {"k": ["ann", "ben"]}}))]
#[case::range(json!({"range": {"k": {"gte": "a"}}}))]
#[case::prefix(json!({"prefix": {"k": "a"}}))]
#[case::wildcard(json!({"wildcard": {"k": "*"}}))]
#[case::regexp(json!({"regexp": {"k": "a.*"}}))]
#[case::fuzzy(json!({"fuzzy": {"k": "anm"}}))]
#[case::words(json!({"match": {"t": "ann"}}))]
#[case::phrase(json!({"match_phrase": {"t": "ann"}}))]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"t": "an"}}))]
#[case::span_term(json!({"span_term": {"t": "ann"}}))]
#[case::combined_fields(json!({"combined_fields": {"query": "ann", "fields": ["t"]}}))]
#[case::more_like_this(json!({"more_like_this": {
    "like": "ann", "fields": ["t"], "min_term_freq": 1, "min_doc_freq": 1
}}))]
#[case::intervals(json!({"intervals": {"t": {"match": {"query": "ann"}}}}))]
#[case::date(json!({"range": {"date": {"gte": "2000"}}}))]
#[case::number(json!({"term": {"o.m": 1}}))]
#[case::in_a_flat_object(json!({"term": {"flat.k": "ann"}}))]
#[case::a_flat_object(json!({"term": {"flat": "ann"}}))]
#[case::query_string(json!({"query_string": {"query": "k:ann OR t:ann"}}))]
#[case::fields(json!({"multi_match": {"query": "ann", "fields": ["k", "t"]}}))]
#[case::nested(json!({"nested": {"path": "in", "query": {"term": {"in.k": "ann"}}}}))]
#[case::cross_fields(json!({"multi_match": {"query": "ann", "fields": ["k", "t"], "type": "cross_fields"}}))]
#[case::simple(json!({"simple_query_string": {"query": "ann", "fields": ["k", "t"]}}))]
#[case::inside(json!({"constant_score": {"filter": {"bool": {"must": [{"term": {"k": "ann"}}]}}}}))]
fn no_query_finds_a_real_value(#[case] query: Value) {
    let (people, masked) = named();
    let aggregation = json!({"filter": query});
    let body = json!({"query": query, "aggs": {"all": {"global": {}, "aggs": {"a": aggregation}}}});

    let found = people.search_in("named", &body, masked);
    let real = people.search_in("named", &body, Restriction::default());

    assert_eq!(found.total, Some((0, true)));
    let aggregations = found.aggregations.unwrap();
    assert_eq!(aggregations["all"]["a"]["doc_count"], 0);
    let is_mask = query == json!({"term": {"k": "y"}});
    assert_eq!(real.total.is_some_and(|(count, _)| count > 0), !is_mask);
}

#[rstest]
#[case::another_field(json!({"term": {"n": 1}}), &["1"])]
#[case::a_field_inside(json!({"term": {"t.raw": "bea"}}), &["0"])]
#[case::has_one(json!({"exists": {"field": "k"}}), &["0", "1", "2", "3", "5"])]
#[case::has_words(json!({"exists": {"field": "t"}}), &["0", "1", "2", "3", "5"])]
#[case::has_none(json!({"bool": {"must_not": [{"exists": {"field": "k"}}]}}), &["4"])]
#[case::nested(
    json!({"nested": {"path": "in", "query": {"bool": {"must": [{"exists": {"field": "in.k"}}, {"term": {"in.n": 1}}]}}}}),
    &["0", "1"]
)]
#[case::nested_objects_with_one(json!({"nested": {"path": "in", "query": {"exists": {"field": "in.k"}}}}), &["0", "1", "2", "3", "4", "5"])]
#[case::an_object(json!({"bool": {"must": [{"exists": {"field": "o"}}, {"term": {"n": 2}}]}}), &["2"])]
fn other_queries_find_documents(#[case] query: Value, #[case] expected: &[&str]) {
    let (people, masked) = named();

    let found = people.search_in("named", &json!({"query": query}), masked);

    assert_eq!(super::ids(&found), expected);
}

/// The query of a role names the real values, which its users do not see.
#[test]
fn the_query_of_a_role_reads_the_real_values() {
    let (people, masked) = named();
    let node = crate::json_tree::parse(r#"{"term": {"k": "ann"}}"#).unwrap();
    let restriction = Restriction {
        query: Some(crate::search::query::parse(&node).unwrap()),
        ..masked
    };

    let every = people.search_in("named", &json!({}), restriction.clone());
    let guess = json!({"query": {"term": {"k": "ann"}}});
    let guessed = people.search_in("named", &guess, restriction);

    assert_eq!(super::ids(&every), ["1", "3"]);
    assert_eq!(guessed.total, Some((0, true)));
}
