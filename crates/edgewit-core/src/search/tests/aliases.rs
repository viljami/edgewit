//! Field aliases (ADR 0182): a search that names one answers as if it named the field it stands for.

use std::collections::BTreeMap;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::{
    field_caps,
    mapping::Mappings,
    search::{count, explain, validate},
};

/// Each field `x` has an alias `ax`.
#[fixture]
fn aliased() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let alias = |path: &str| json!({"type": "alias", "path": path});
    meta.mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "bare": {"type": "long", "doc_values": false},
        "abare": alias("bare"),
        "o": {"type": "nested", "properties": {"n": {"type": "long"}, "an": alias("o.n")}},
        "p": {"properties": {"at": alias("t"), "ak": alias("k")}},
        "at": alias("t"),
        "ar": alias("t.raw"),
        "ak": alias("k"),
        "an": alias("n"),
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, text, number) in [
        ("1", "quick brown", 3),
        ("2", "brown fox", 1),
        ("3", "lazy dog", 2),
    ] {
        let objects = json!([{"n": number}, {"n": number + 1}]);
        items.put(
            id,
            &json!({"t": text, "k": text, "n": number, "o": objects}),
        );
    }
    items.put("4", &json!({}));
    items.engine.refresh("items").unwrap();
    items
}

/// `value` with the names of the aliases replaced by those of the fields.
fn by_target(value: &Value) -> Value {
    let mut text = value.to_string();
    for (alias, target) in [
        ("p.ak", "k"),
        ("o.an", "o.n"),
        ("at", "t"),
        ("ar", "t.raw"),
        ("ak", "k"),
        ("an", "n"),
    ] {
        text = text.replace(&format!("\"{alias}\""), &format!("\"{target}\""));
        text = text.replace(&format!("{alias}:"), &format!("{target}:"));
    }
    serde_json::from_str(&text).unwrap()
}

fn brown() -> Value {
    json!({"match": {"at": "brown"}})
}

#[rstest]
#[case::query(json!({"query": brown()}))]
#[case::highlight(json!({"query": brown(), "highlight": {"fields": {"at": {}}}}))]
#[case::highlight_by_target(json!({"query": {"match": {"t": "brown"}}, "highlight": {"fields": {"at": {}}}}))]
#[case::highlight_a_multi_field(json!({"query": {"term": {"ar": "brown fox"}}, "highlight": {"fields": {"ar": {}}}}))]
#[case::query_string(json!({"query": {"query_string": {"query": "an:3 OR ak:x"}}, "highlight": {"fields": {"ak": {}}}}))]
#[case::exists_words(json!({"query": {"exists": {"field": "at"}}}))]
#[case::fields(json!({"fields": ["at", "ar", "p.ak"], "docvalue_fields": ["an"]}))]
#[case::sort(json!({"sort": [{"an": "desc"}]}))]
#[case::page(json!({"sort": [{"an": "asc"}], "search_after": [1]}))]
#[case::collapse(json!({"collapse": {"field": "ak"}, "sort": ["an"]}))]
#[case::rescore(json!({"query": brown(), "rescore": {"window_size": 5, "query": {"rescore_query": {"match": {"at": "fox"}}}}}))]
#[case::explain(json!({"query": brown(), "explain": true}))]
#[case::slice(json!({"slice": {"id": 1, "max": 2, "field": "an"}}))]
#[case::suggest(json!({"query": brown(), "suggest": {"s": {"text": "brwn", "term": {"field": "at"}}}}))]
#[case::inner_hits(json!({"query": {"nested": {"path": "o", "query": {"range": {"o.an": {"gt": 1}}}, "inner_hits": {"sort": ["o.an"]}}}}))]
#[case::sum(json!({"aggs": {"a": {"terms": {"field": "ak"}, "aggs": {"m": {"max": {"field": "an"}}}}}}))]
fn a_search_answers_as_for_the_target(aliased: Items, #[case] body: Value) {
    let target = by_target(&body);
    assert_ne!(body, target);
    let shown = |body: &Value| {
        let found = aliased.search(body).unwrap();
        let answer = json!({
            "total": found.total,
            "hits": found.hits,
            "aggs": found.aggregations,
            "suggest": found.suggest,
        });
        by_target(&answer)
    };
    let expected = shown(&target);
    assert_ne!(expected["hits"], json!([]));
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case::an_object(json!({"exists": {"field": "p"}}), &["1", "2", "3"])]
// A field and its alias count twice, and once in a pattern that names both.
#[case::pattern(json!({"query_string": {"query": "fox", "fields": ["*t"]}}), &["2"])]
fn names_reach_the_aliases(aliased: Items, #[case] query: Value, #[case] expected: &[&str]) {
    let mut ids = aliased.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids, expected);
}

#[rstest]
fn a_pattern_with_a_field_and_its_alias_boosts_it_twice(aliased: Items) {
    let score = |fields: Value| {
        let query =
            json!({"multi_match": {"query": "fox", "fields": fields, "type": "most_fields"}});
        aliased
            .search(&json!({"query": query}))
            .unwrap()
            .max_score
            .unwrap()
            .as_f64()
            .unwrap()
    };
    let once = score(json!(["t"]));
    for (fields, times) in [
        (json!(["at"]), 1.0),
        (json!(["at", "t"]), 2.0),
        (json!(["*t^3"]), 27.0),
    ] {
        assert!(
            (score(fields.clone()) - times * once).abs() < 1e-5,
            "{fields}"
        );
    }
}

#[rstest]
fn other_searches_name_the_target(aliased: Items) {
    let targets = aliased.targets();
    let parse = |query: &Value| {
        let node = crate::json_tree::parse(&query.to_string()).unwrap();
        super::super::query::parse(&node).unwrap()
    };
    let (query, filters) = (parse(&brown()), BTreeMap::new());
    let checked = validate::validate(&targets, &query, &filters, true);
    assert_eq!(checked[0].result, Ok("t:brown".to_owned()));
    assert_eq!(count(&targets, &query), Ok(2));
    let (meta, shard) = &targets[0];
    let (matches, why) = explain::explain(meta, shard, &query, &filters, "1")
        .unwrap()
        .unwrap();
    assert!(matches);
    assert!(
        why["description"]
            .as_str()
            .unwrap()
            .starts_with("weight(t:brown in ")
    );
}

#[rstest]
fn an_alias_has_what_its_target_can(aliased: Items) {
    let metas = [aliased.targets()[0].0.clone()];
    let caps = field_caps::render(&metas, &["a*"], false);
    assert_eq!(caps["fields"]["at"]["text"]["aggregatable"], false);
    assert_eq!(caps["fields"]["ak"]["keyword"]["aggregatable"], true);
}

#[rstest]
#[case::collapse(json!({"collapse": {"field": "abare"}}), "cannot collapse on field `abare` without `doc_values`")]
#[case::slice(json!({"slice": {"id": 0, "max": 2, "field": "abare"}}), "cannot load numeric doc values on bare")]
fn an_alias_lacks_what_its_target_lacks(aliased: Items, #[case] body: Value, #[case] reason: &str) {
    let error = aliased.search(&body).unwrap_err();
    assert_eq!(error.detail.unwrap().cause.unwrap().reason, reason);
}

#[rstest]
fn inner_hits_sorted_by_an_alias_show_its_values(aliased: Items) {
    let nested = json!({"path": "o", "query": {"match_all": {}},
        "inner_hits": {"sort": [{"o.an": "desc"}]}});
    let query = json!({"bool": {"must": [{"nested": nested}], "filter": [{"term": {"n": 3}}]}});
    let found = aliased.search(&json!({"query": query})).unwrap();
    let hits = json!(found.hits);
    let sorts = hits[0]["inner_hits"]["o"]["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter();
    assert_eq!(
        sorts.map(|hit| hit["sort"].clone()).collect::<Vec<_>>(),
        [json!([4]), json!([3])]
    );
}
