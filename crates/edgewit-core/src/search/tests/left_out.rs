//! Searches of an index whose mappings say what `_source` shows (ADR 0365).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::mapping::Mappings;

/// One document of an index without `_source`.
#[fixture]
fn off() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let mappings = json!({"_source": {"enabled": false}, "properties": {
        "n": {"type": "long"},
        "o": {"type": "nested", "properties": {"n": {"type": "long"}}},
    }});
    meta.mappings = Mappings::parse(&mappings).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    items.put("1", &json!({"n": 3, "o": [{"n": 4}]}));
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
fn hits_show_no_source(off: Items) {
    let inner = json!({"nested": {"path": "o", "query": {"term": {"o.n": 4}}, "inner_hits": {}}});
    let query = json!({"bool": {"must": [inner, {"ids": {"values": "1"}}]}});
    let found = off.search(&json!({ "query": query })).unwrap();
    let [hit] = &*found.hits else {
        panic!("{:?}", found.hits);
    };
    assert_eq!(hit.get("_source"), None, "{hit}");
    let inner = &hit["inner_hits"]["o"]["hits"]["hits"][0];
    assert_eq!(inner["_nested"], json!({"field": "o", "offset": 0}));
    assert_eq!(inner.get("_source"), None, "{inner}");
}

#[rstest]
#[case::nothing(json!(false), true)]
#[case::all(json!(true), true)]
#[case::a_part(json!(["n"]), false)]
fn a_part_of_no_source_is_refused(off: Items, #[case] source: Value, #[case] answers: bool) {
    let found = off.search(&json!({ "_source": source }));
    let why = "unable to fetch fields from _source field: _source is disabled in the mappings for index [items]";
    match found {
        Ok(_) => assert!(answers),
        Err(refused) => {
            assert!(!answers);
            assert_eq!(refused.detail.unwrap().cause.unwrap().reason, why);
        }
    }
}
