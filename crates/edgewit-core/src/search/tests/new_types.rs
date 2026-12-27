//! `wildcard`, `flat_object`, `match_only_text` and `binary` fields (ADRs 0195 to 0198). The compat tests compare them
//! with OpenSearch; these are the searches that it refuses or gets wrong, and what each type's own code decides.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

#[fixture]
fn typed() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "w": {"type": "wildcard"},
        "f": {"type": "flat_object"},
        "bare": {"type": "flat_object", "index": false},
        "whole": {"type": "alias", "path": "f"},
        "part": {"type": "alias", "path": "f.a"},
        "m": {"type": "match_only_text"},
        "t": {"type": "text"},
        "b": {"type": "binary", "doc_values": true, "store": true},
        "kept": {"type": "binary"},
        "h": {"type": "hll"},
        "off": {"type": "keyword", "index": false, "doc_values": false},
        "o": {"properties": {"n": {"type": "long"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, word, text, bytes) in [
        ("1", "ab", "quick quick fox", "gA=="),
        ("2", "abc", "quick brown fox", "AQ=="),
        ("3", "b", "lazy dog", "fw=="),
    ] {
        let flat = json!({"a": word, "a=b": "c", "deep": {"n": [1, null, true]}});
        items.put(
            id,
            &json!({"w": word, "f": flat, "bare": flat, "m": text, "t": text, "b": bytes, "kept": bytes}),
        );
    }
    items.put("4", &json!({}));
    items.engine.refresh("items").unwrap();
    items
}

fn found(items: &Items, query: &Value) -> Vec<String> {
    let mut ids = items.ids(&json!({ "query": query }));
    ids.sort();
    ids
}

#[rstest]
#[case::wildcard("w")]
#[case::flat_object("f")]
#[case::path("f.a")]
#[case::not_indexed("bare.a")]
#[case::path_of_an_alias("whole.a")]
#[case::alias_of_a_path("part")]
fn values_are_searched_as_keywords(typed: Items, #[case] field: &str) {
    for (query, expected) in [
        (json!({"term": {field: "ab"}}), &["1"][..]),
        (json!({"prefix": {field: "ab"}}), &["1", "2"]),
        (json!({"range": {field: {"gt": "ab", "lt": "b"}}}), &["2"]),
        (json!({"fuzzy": {field: "abd"}}), &["1", "2"]),
        (json!({"regexp": {field: "ab|b"}}), &["1", "3"]),
    ] {
        assert_eq!(found(&typed, &query), expected, "{query}");
    }
}

#[rstest]
#[case::wildcard("w")]
#[case::path("f.a")]
#[case::not_indexed("bare.a")]
#[case::path_of_an_alias("whole.a")]
fn values_sort_and_group(typed: Items, #[case] field: &str) {
    let body = json!({"sort": [{field: "desc"}], "aggs": {
        "words": {"terms": {"field": field, "order": {"_key": "asc"}}},
        "distinct": {"cardinality": {"field": field}},
        "none": {"missing": {"field": field}},
    }});
    assert_eq!(typed.ids(&body), ["3", "2", "1", "4"]);
    let aggs = typed.search(&body).unwrap().aggregations.unwrap();
    let keys: Vec<&Value> = (0..3)
        .map(|at| &aggs["words"]["buckets"][at]["key"])
        .collect();
    assert_eq!(keys, ["ab", "abc", "b"]);
    assert_eq!(aggs["distinct"]["value"], 3);
    assert_eq!(aggs["none"]["doc_count"], 1);
}

#[rstest]
#[case::key_with_an_equals_sign("f.a=b", "c", 3)]
#[case::nothing_at_its_start("f.a", "b=c", 0)]
#[case::number("f.deep.n", "1", 3)]
#[case::boolean("f.deep.n", "true", 3)]
#[case::object("f.deep", "1", 0)]
#[case::beside("f.dee", "1", 0)]
fn a_path_has_its_own_values(
    typed: Items,
    #[case] field: &str,
    #[case] value: &str,
    #[case] expected: usize,
) {
    let hits = found(&typed, &json!({"term": {field: value}}));
    assert_eq!(hits.len(), expected);
}

#[rstest]
#[case::whole("f", json!(["{a=ab, a=b=c, deep={n=[1, null, true]}}"]))]
#[case::path("f.a", json!(["ab"]))]
#[case::list("f.deep.n", json!(["1", "true"]))]
#[case::path_of_an_alias("whole.a", json!(["ab"]))]
fn fields_show_a_path_by_its_values(typed: Items, #[case] field: &str, #[case] expected: Value) {
    let body = json!({"query": {"ids": {"values": ["1"]}}, "fields": [field]});
    let hits = typed.search(&body).unwrap().hits;
    assert_eq!(hits[0]["fields"], json!({ field: expected }));
}

#[rstest]
#[case::word(json!({"match": {"m": "quick"}}), 1.0)]
#[case::words(json!({"match": {"m": "quick fox"}}), 2.0)]
#[case::boosted(json!({"match": {"m": {"query": "quick fox", "boost": 3}}}), 6.0)]
#[case::phrase(json!({"match_phrase": {"m": {"query": "quick fox", "boost": 2}}}), 2.0)]
#[case::term(json!({"term": {"m": {"value": "quick", "boost": 4}}}), 4.0)]
fn match_only_text_scores_one_a_word(typed: Items, #[case] query: Value, #[case] expected: f64) {
    let found = typed.search(&json!({ "query": query })).unwrap();
    assert_eq!(found.max_score, Some(json!(expected)));
}

/// Their Base64 would put `+w` before `AQ`, and signed bytes `gA` before both.
#[rstest]
fn binary_values_are_in_the_order_of_their_bytes(typed: Items) {
    let bytes = json!(["+w==", "gA==", "AQ==", "AQ=="]);
    typed.put("5", &json!({"b": bytes, "kept": bytes}));
    typed.engine.refresh("items").unwrap();
    let body =
        json!({"docvalue_fields": ["b"], "fields": ["kept"], "query": {"ids": {"values": ["5"]}}});
    let hits = typed.search(&body).unwrap().hits;
    assert_eq!(
        hits[0]["fields"],
        json!({"b": ["AQ", "gA", "+w"], "kept": bytes})
    );
}

#[rstest]
#[case::term(json!({"term": {"b": "AQ"}}), "Binary fields do not support searching")]
#[case::terms(json!({"terms": {"b": ["AQ"]}}), "Binary fields do not support searching")]
#[case::not_kept(json!({"term": {"kept": "AQ"}}), "Binary fields do not support searching")]
#[case::range(json!({"range": {"b": {"gte": "AQ"}}}), "Field [b] of type [binary] does not support range queries")]
#[case::phrase(json!({"match_phrase": {"b": "a b"}}), "field:[b] was indexed without position data; cannot run PhraseQuery")]
#[case::sketch(json!({"term": {"h": "AQ"}}), "Term queries are not supported on [hll] fields")]
#[case::one_word(json!({"match_phrase": {"b": "a"}}), "Binary fields do not support searching")]
#[case::words_of_an_analyzer(json!({"match_phrase": {"b": {"query": "a b", "analyzer": "keyword"}}}), "Binary fields do not support searching")]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"b": "a b"}}), "field:[b] was indexed without position data; cannot run PhraseQuery")]
#[case::one_prefix(json!({"match_phrase_prefix": {"b": "a"}}), "Can only use phrase prefix queries on text fields - not on [b] which is of type [binary]")]
#[case::neither_indexed_nor_listed(json!({"term": {"off": "x"}}), "it is both not indexed, and does not have doc_values enabled.")]
fn some_fields_are_not_searched(typed: Items, #[case] query: Value, #[case] reason: &str) {
    let error = typed.search(&json!({ "query": query })).unwrap_err();
    let cause = error.detail.unwrap().cause.unwrap();
    assert!(cause.reason.ends_with(reason), "{}", cause.reason);
}

#[rstest]
#[case::unbounded_range(json!({"range": {"b": {}}}), &["1", "2", "3"])]
#[case::exists(json!({"exists": {"field": "b"}}), &["1", "2", "3"])]
#[case::phrase_if_it_can_be(json!({"multi_match": {"query": "a b", "fields": ["b"], "type": "phrase_prefix", "lenient": true}}), &[])]
#[case::only_kept(json!({"exists": {"field": "kept"}}), &[])]
#[case::range_of_an_object(json!({"range": {"o": {"gte": 1}}}), &[])]
fn bytes_are_there_or_not(typed: Items, #[case] query: Value, #[case] expected: &[&str]) {
    assert_eq!(found(&typed, &query), expected);
}

#[rstest]
#[case::flat_object(json!({"fields": [{"field": "f.a", "format": "x"}]}), "Field [f.a] of type [flat_object] doesn't support formats.")]
#[case::binary(json!({"fields": [{"field": "b", "format": "x"}]}), "Field [b] doesn't support formats.")]
#[case::whole_object(json!({"sort": ["f"]}), "Field [f] of type [flat_object] does not support doc_value in root field")]
#[case::sketch(json!({"sort": ["h"]}), "Sorting is not supported on [hll] fields")]
#[case::alias(json!({"sort": ["whole"]}), "Field [f] of type [flat_object] does not support doc_value in root field")]
fn what_they_do_not_show_is_refused(typed: Items, #[case] body: Value, #[case] reason: &str) {
    let error = typed.search(&body).unwrap_err();
    let cause = error.detail.and_then(|detail| detail.cause);
    assert_eq!(cause.map_or(error.reason, |cause| cause.reason), reason);
}

/// A `match` of one field in a `multi_match` is read as its words' scores, but not where each word is a constant.
#[rstest]
fn the_best_of_fields_scores_a_match_only_text_by_words(typed: Items) {
    let query = json!({"multi_match": {"query": "quick fox", "fields": ["m", "t"]}});
    let found = typed.search(&json!({ "query": query })).unwrap();
    assert_eq!(found.max_score, Some(json!(2.0)));
}
