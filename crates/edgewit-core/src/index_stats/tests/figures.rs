//! What each metric shows of one shard.

use std::{collections::BTreeMap, time::Duration};

use serde_json::{Value, json};

use super::{super::of_copy, *};
use crate::mapping::Mappings;

/// An index with three documents, each in a segment of its own, merged into two; one is deleted since.
fn merged(dir: &tempfile::TempDir) -> Engine {
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "title": {"type": "text"},
        "names": {"properties": {"first": {"type": "completion"}, "last": {"type": "completion"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    for id in ["1", "2", "3"] {
        let source = r#"{"title": "a quick fox"}"#.to_owned();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
        engine.refresh("logs").unwrap();
    }
    engine.force_merge("logs", 2).unwrap();
    engine.refresh("logs").unwrap();
    shard.write("3", |_| Ok(Change::Delete)).unwrap();
    shard.counters.got(true, Duration::from_millis(1500));
    shard.counters.got(false, Duration::from_millis(500));
    engine
}

fn copy(engine: &Engine) -> Value {
    of_copy(engine, &engine.targets("logs").unwrap()[0])
}

#[test]
fn a_shard_shows_its_work() {
    let dir = tempfile::tempdir().unwrap();
    let engine = merged(&dir);
    let all = copy(&engine);

    let get = json!({
        "total": 2, "getTime": "2s", "time_in_millis": 2000, "exists_total": 1, "exists_time_in_millis": 1500,
        "missing_total": 1, "missing_time_in_millis": 500, "current": 0,
    });
    assert_eq!(all["get"], get);
    // One of the two groups of segments was a single one, which stayed as it was.
    assert_eq!(all["merges"]["total"], 1);
    assert_eq!(all["merges"]["total_docs"], 2);
    assert!(all["merges"]["total_size_in_bytes"].as_u64() > Some(0));
    assert!(all["refresh"]["total"].as_u64() >= Some(3));
    assert_eq!(all["refresh"]["external_total"], all["refresh"]["total"]);
    assert!(all["flush"]["total"].as_u64() > Some(0));
    assert_eq!(all["segments"]["count"], 2);
    assert_eq!(all["segments"]["file_sizes"], json!({}));
    assert_eq!(all["translog"]["operations"], 1);
    assert!(all["translog"]["size_in_bytes"].as_u64() > Some(0));
    assert_eq!(all["search"]["open_contexts"], 0);

    let newest = json!({"max_seq_no": 3, "local_checkpoint": 3, "global_checkpoint": 3});
    assert_eq!(all["seq_no"], newest);
    let path = dir.path().to_str().unwrap();
    let place = json!({"state_path": path, "data_path": path, "is_custom_data_path": false});
    assert_eq!(all["shard_path"], place);
}

#[test]
fn what_a_shard_never_does_is_zero() {
    let dir = tempfile::tempdir().unwrap();
    let all = copy(&merged(&dir));
    let warmer = json!({"current": 0, "total": 0, "total_time_in_millis": 0});
    assert_eq!(all["warmer"], warmer);
    let kept = json!({"memory_size_in_bytes": 0, "evictions": 0, "hit_count": 0, "miss_count": 0});
    assert_eq!(all["request_cache"], kept);
    assert_eq!(all["query_cache"]["cache_count"], 0);
    let empty = json!({"memory_size_in_bytes": 0, "evictions": 0});
    assert_eq!(all["fielddata"], empty);
    assert_eq!(all["completion"], json!({"size_in_bytes": 0}));
}

#[test]
fn an_open_scroll_and_an_open_point_in_time_are_two_contexts() {
    let dir = tempfile::tempdir().unwrap();
    let engine = merged(&dir);
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    let _scroll = shard.counters.scrolls.begin();
    let _pits = (shard.counters.pits.begin(), shard.counters.pits.begin());
    assert_eq!(copy(&engine)["search"]["open_contexts"], 3);
}

#[test]
fn fields_and_kinds_of_files_are_shown_when_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let engine = merged(&dir);
    let asked = Asked {
        completion_fields: Some("title,*first"),
        file_sizes: true,
        ..of(&["completion", "segments"])
    };
    let all = node_totals(&engine, &asked).unwrap();
    let zero = json!({"size_in_bytes": 0});
    assert_eq!(all["completion"]["fields"], json!({"names.first": zero}));

    let kinds = all["segments"]["file_sizes"].as_object().unwrap();
    let described: BTreeMap<&str, &str> = kinds
        .iter()
        .map(|(ending, kind)| (ending.as_str(), kind["description"].as_str().unwrap()))
        .collect();
    for (ending, kind) in [
        ("idx", "Postings"),
        ("pos", "Positions"),
        ("term", "Term Dictionary"),
        ("store", "Field Data"),
        ("fast", "DocValues"),
        ("fieldnorm", "Norms"),
        ("json", "Others"),
    ] {
        assert_eq!(described.get(ending), Some(&kind), "{ending}");
    }
    assert!(kinds["term"]["size_in_bytes"].as_u64() > Some(0));
}
