//! Searches of `text` fields that are indexed and weighed in other ways (ADR 0209). The scores are those of OpenSearch
//! 3.10.1, which the compat tests `word_parameters` compare in full.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

mod analyzed;

const TEXTS: [&str; 7] = [
    "the quick fox",
    "quick quick brown dog",
    "a fox and the quick brown fox and the dog",
    "the",
    "dog dogs dogma",
    "quick fox quick fox",
    "quick fox fox fox fox fox fox jumps over many other words here in this text",
];

#[fixture]
fn texts() -> Items {
    let ways = json!({
        "docs": {"index_options": "docs"},
        "any_length": {"norms": false},
        "docs_any_length": {"index_options": "docs", "norms": false},
        "boosted": {"boost": 2},
        "constant_boosted": {"similarity": "boolean", "boost": 3},
        "pairs": {"index_phrases": true},
        "starts": {"index_prefixes": {}},
        "short_starts": {"index_prefixes": {"min_chars": 1, "max_chars": 2}, "index_options": "docs"},
        "pairs_constant": {"index_phrases": true, "similarity": "boolean"},
        "pairs_any_length": {"index_phrases": true, "norms": false, "boost": 2},
        "sorted": {"fielddata": true},
    });
    let mut fields = ways.as_object().unwrap().clone();
    for field in fields.values_mut() {
        field["type"] = "text".into();
    }
    fields.insert("flag".to_owned(), json!({"type": "boolean"}));
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({ "properties": fields })).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, text) in TEXTS.iter().enumerate() {
        let source: serde_json::Map<String, Value> = ways
            .as_object()
            .unwrap()
            .keys()
            .map(|field| (field.clone(), (*text).into()))
            .collect();
        let mut source = Value::Object(source);
        source["flag"] = (id < 3).into();
        items.put(&id.to_string(), &source);
    }
    items.engine.refresh("items").unwrap();
    items
}

/// The hits of `query` as `id:score`.
fn scored(items: &Items, query: &Value) -> Vec<String> {
    let found = items.search(&json!({ "query": query })).unwrap();
    let hits = found.hits.iter().map(|hit| {
        let score = hit["_score"].as_f64().unwrap();
        format!("{}:{score:.3}", hit["_id"].as_str().unwrap())
    });
    hits.collect()
}

#[rstest]
#[case::term_docs(json!({"term": {"docs": {"value": "fox", "boost": 1.5}}}), &["5:0.502", "0:0.447", "2:0.312", "6:0.239"])]
#[case::term_any_length(json!({"term": {"any_length": {"value": "fox", "boost": 1.5}}}), &["6:0.802", "2:0.703", "5:0.703", "0:0.594"])]
#[case::term_docs_any_length(json!({"term": {"docs_any_length": {"value": "fox", "boost": 1.5}}}), &["0:0.572", "2:0.572", "5:0.572", "6:0.572"])]
#[case::term_constant_boosted(json!({"term": {"constant_boosted": {"value": "fox", "boost": 1.5}}}), &["0:4.500", "2:4.500", "5:4.500", "6:4.500"])]
#[case::term_boosted(json!({"term": {"boosted": {"value": "fox", "boost": 1.5}}}), &["5:1.184", "6:1.182", "0:0.980", "2:0.900"])]
#[case::phrase_any_length(json!({"match_phrase": {"any_length": "quick fox"}}), &["5:0.774", "0:0.654", "6:0.654"])]
#[case::phrase_constant_boosted(json!({"match_phrase": {"constant_boosted": "quick fox"}}), &["0:1.000", "5:1.000", "6:1.000"])]
#[case::phrase_pairs(json!({"match_phrase": {"pairs": "quick fox"}}), &["5:0.499", "0:0.428", "6:0.188"])]
#[case::phrase_pairs_constant(json!({"match_phrase": {"pairs_constant": "quick fox"}}), &["0:1.000", "5:1.000", "6:1.000"])]
#[case::phrase_pairs_any_length(json!({"match_phrase": {"pairs_any_length": "quick fox"}}), &["5:0.564", "0:0.475", "6:0.475"])]
#[case::longer_phrase_pairs(json!({"match_phrase": {"pairs": {"query": "the quick fox", "boost": 2}}}), &["0:2.130"])]
#[case::longer_phrase_pairs_any_length(json!({"match_phrase": {"pairs_any_length": {"query": "the quick fox", "boost": 2}}}), &["0:2.362"])]
#[case::loose_phrase_pairs(json!({"match_phrase": {"pairs": {"query": "quick fox", "slop": 2}}}), &["5:0.652", "0:0.540", "6:0.253", "2:0.203"])]
#[case::start_of_a_phrase_pairs(json!({"match_phrase_prefix": {"pairs": "brown do"}}), &["1:2.788"])]
#[case::start_of_a_phrase_starts(json!({"match_phrase_prefix": {"starts": "brown do"}}), &["1:1.039"])]
#[case::start_of_a_word_starts(json!({"match_phrase_prefix": {"starts": "do"}}), &["4:0.739", "1:0.609", "2:0.609"])]
#[case::start_of_a_word_short_starts(json!({"match_phrase_prefix": {"short_starts": "do"}}), &["1:0.582", "2:0.582", "4:0.582"])]
#[case::start_of_a_word_boosted(json!({"match_phrase_prefix": {"boosted": "do"}}), &["4:2.371", "1:0.432", "2:0.291"])]
#[case::start_with_a_limit_starts(json!({"match_phrase_prefix": {"starts": {"query": "do", "max_expansions": 1}}}), &["4:0.739", "1:0.609", "2:0.609"])]
#[case::prefix_starts(json!({"prefix": {"starts": "do"}}), &["1:1.000", "2:1.000", "4:1.000"])]
#[case::prefix_short_starts(json!({"prefix": {"short_starts": "do"}}), &["1:1.000", "2:1.000", "4:1.000"])]
#[case::words_and_a_start_starts(json!({"match_bool_prefix": {"starts": "quick fo"}}), &["5:1.257", "0:1.213", "2:1.132", "6:1.100", "1:0.257"])]
#[case::fuzzy_boosted(json!({"fuzzy": {"boosted": "fxo"}}), &["5:0.263", "6:0.263", "0:0.218", "2:0.200"])]
#[case::fuzzy_constant_boosted(json!({"fuzzy": {"constant_boosted": "fxo"}}), &["0:0.667", "2:0.667", "5:0.667", "6:0.667"])]
fn scores_are_as_in_opensearch(texts: Items, #[case] query: Value, #[case] expected: &[&str]) {
    let mut found = scored(&texts, &query);
    // Equal scores come in the order of their documents.
    found.sort_by(|a, b| {
        let score = |hit: &str| hit[2..].parse::<f64>().unwrap();
        score(b).total_cmp(&score(a)).then_with(|| a.cmp(b))
    });
    assert_eq!(found, expected);
}

/// The words of a phrase must be known to stand side by side.
#[rstest]
#[case::phrase(json!({"match_phrase": {"docs": "quick fox"}}))]
#[case::start(json!({"match_phrase_prefix": {"short_starts": "quick fo"}}))]
fn phrases_need_places(texts: Items, #[case] query: Value) {
    let error = texts.search(&json!({ "query": query })).unwrap_err();
    let cause = error.detail.unwrap().cause.unwrap().reason;
    assert!(
        cause.contains("was indexed without position data"),
        "{cause}"
    );
}

/// One flag, however it is written or asked for, is as rare as it is; both together are every document that has one.
#[rstest]
#[case::list(json!({"terms": {"flag": [true]}}), &["0:0.376", "1:0.376", "2:0.376"])]
#[case::list_of_the_same(json!({"terms": {"flag": [true, "true"]}}), &["0:0.376", "1:0.376", "2:0.376"])]
#[case::range(json!({"range": {"flag": {"gt": false}}}), &["0:0.376", "1:0.376", "2:0.376"])]
#[case::both(json!({"terms": {"flag": [true, false]}}), &["0:1.000", "1:1.000", "2:1.000", "3:1.000", "4:1.000", "5:1.000", "6:1.000"])]
fn flags_are_weighed(texts: Items, #[case] query: Value, #[case] expected: &[&str]) {
    assert_eq!(scored(&texts, &query), expected);
}

/// `min` is the first of a document's words, `max` the last.
#[rstest]
#[case::ascending(json!([{"sorted": "asc"}, "_doc"]), &["2", "1", "4", "0", "5", "6", "3"])]
#[case::descending(json!([{"sorted": "desc"}, "_doc"]), &["6", "0", "2", "3", "1", "5", "4"])]
fn fielddata_sorts_by_words(texts: Items, #[case] sort: Value, #[case] expected: &[&str]) {
    assert_eq!(texts.ids(&json!({ "sort": sort })), expected);
}
