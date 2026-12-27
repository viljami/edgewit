use std::sync::Arc;

use serde_json::{Value, json};

use super::HIDDEN;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};

/// The aggregations of three documents that stand for 2, 3 and 5 others, in groups `a` and `b`.
fn weighed(aggs: &Value) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("i").unwrap();
    let mapping = json!({"properties": {"k": {"type": "keyword"}, "w": {"type": "long"}, "s": {"type": "double"}, "c": {"type": "long"}}});
    meta.mappings = Mappings::parse(&mapping).unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("i", "0").unwrap();
    for (id, k, w, s, c) in [
        ("0", "a", 2, 10.0, 2),
        ("1", "a", 3, 2.0, 1),
        ("2", "b", 5, 8.0, 4),
    ] {
        let source = json!({"k": k, "w": w, "s": s, "c": c}).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
    shard.refresh().unwrap();
    let body = json!({"size": 0, "aggs": aggs}).to_string();
    let node = json_tree::parse(&body).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let found = search::search(&engine.targets("i").unwrap(), &request).unwrap();
    Value::Object(found.aggregations.unwrap())
}

fn hidden(of: &str) -> String {
    format!("{HIDDEN}{of}")
}

#[test]
fn buckets_and_averages_go_by_what_documents_stand_for() {
    let found = weighed(&json!({
        "k": {"terms": {"field": "k"}, "aggs": {
            hidden(""): {"sum": {"field": "w"}},
            hidden("mean"): {"sum": {"field": "c"}},
            "mean": {"avg": {"field": "s"}},
            "top": {"max": {"field": "s"}},
        }},
        hidden("all"): {"sum": {"field": "c"}},
        "all": {"value_count": {"field": "s"}},
        "plain": {"value_count": {"field": "s"}},
    }));
    assert_eq!(
        found,
        json!({
            "k": {"doc_count_error_upper_bound": 0, "sum_other_doc_count": 0, "buckets": [
                {"key": "a", "doc_count": 5, "mean": {"value": 4.0}, "top": {"value": 10.0}},
                {"key": "b", "doc_count": 5, "mean": {"value": 2.0}, "top": {"value": 8.0}}
            ]},
            "all": {"value": 7}, "plain": {"value": 3}
        })
    );
}

/// The order and the cut go by those counts too.
#[test]
fn buckets_are_ordered_by_those_counts() {
    let found = weighed(&json!({"s": {
        "terms": {"field": "s", "size": 1}, "aggs": {hidden(""): {"sum": {"field": "w"}}}
    }}));
    let found = &found["s"];
    assert_eq!(found["buckets"], json!([{"key": 8.0, "doc_count": 5}]));
    assert_eq!(found["sum_other_doc_count"], 5);
}

#[test]
fn pipelines_read_those_counts() {
    let found = weighed(&json!({
        "k": {"terms": {"field": "k"}, "aggs": {
            hidden(""): {"sum": {"field": "w"}},
            "double": {"bucket_script": {"buckets_path": {"n": "_count"}, "script": "params.n * 2"}},
        }},
        "most": {"max_bucket": {"buckets_path": "k>_count"}},
    }));
    assert_eq!(found["k"]["buckets"][0]["double"]["value"], 10.0);
    assert_eq!(found["most"], json!({"value": 5.0, "keys": ["a", "b"]}));
}

#[test]
fn without_hidden_ones_nothing_changes() {
    let found = weighed(&json!({"k": {"terms": {"field": "k"}}}));
    assert_eq!(found["k"]["buckets"][0]["doc_count"], 2);
}
