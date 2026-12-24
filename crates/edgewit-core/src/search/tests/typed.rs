//! `search_as_you_type` (ADR 0234) without a node around it. The compat tests compare its answers (`search_as_you_type.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::{analysis::registry::Analyzers, mapping::Mappings};

#[fixture]
fn titles() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "f": {"type": "search_as_you_type"},
        "short": {"type": "search_as_you_type", "norms": false},
        "off": {"type": "search_as_you_type", "index": false, "store": true},
        "k": {"type": "keyword"},
    }}))
    .unwrap();
    meta.mappings.bind(&Analyzers::builtin()).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, text) in [("0", "quick brown fox"), ("1", "brown quick"), ("2", "fox")] {
        items.put(id, &json!({"f": text, "short": text, "k": id}));
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::phrase(json!({"match_phrase": {"f": "quick brown"}}), &["0"])]
#[case::phrase_and_start(json!({"match_phrase_prefix": {"f": "quick br"}}), &["0"])]
#[case::phrase_of_keywords(json!({"match_phrase": {"f": {"query": "quick brown", "analyzer": "keyword"}}}), &[])]
#[case::start(json!({"prefix": {"f": "brown q"}}), &["1"])]
#[case::start_of_starts(json!({"prefix": {"f._index_prefix": ""}}), &["0", "1", "2"])]
#[case::one_word_of_a_start(json!({"match_phrase": {"f._index_prefix": "fox"}}), &["0", "2"])]
#[case::a_value(json!({"exists": {"field": "f._3gram"}}), &["0", "1", "2"])]
#[case::a_value_without_norms(json!({"exists": {"field": "short._2gram"}}), &[])]
#[case::runs_not_indexed(json!({"term": {"off._2gram": "quick brown"}}), &[])]
fn what_somebody_types_is_found(titles: Items, #[case] query: Value, #[case] expected: &[&str]) {
    assert_eq!(
        titles.ids(&json!({"query": query, "sort": ["k"]})),
        expected
    );
}

#[rstest]
#[case::not_indexed(json!({"query": {"term": {"off": "quick"}}}), "failed to create query: Cannot search on field [off] since it is not indexed.")]
#[case::phrase_of_starts(json!({"query": {"match_phrase": {"f._index_prefix": "quick brown"}}}), "failed to create query: Can only use phrase queries on text fields - not on [f._index_prefix] which is of type [prefix]")]
#[case::sort(json!({"sort": ["f._2gram"]}), "Fielddata is not supported on field [f._2gram] of type [search_as_you_type]")]
fn what_it_does_not_have_is_refused(titles: Items, #[case] body: Value, #[case] reason: &str) {
    let error = titles.search(&body).unwrap_err();
    let detail = error.detail.unwrap();
    let cause = detail.cause.unwrap();
    assert_eq!(cause.reason, reason);
}
