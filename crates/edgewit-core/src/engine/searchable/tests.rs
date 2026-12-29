use std::sync::Arc;

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{catalog::Catalog, engine::index_from, shard::Change, snapshot::layout};

/// A node with the repository `r`, whose snapshot `s` holds index `logs` of two documents.
fn node(dir: &Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![dir.join("repo")]);
    let body = json!({"type": "fs", "settings": {"location": "r"}});
    engine.repositories().put("r", &body).unwrap();
    engine
        .create_index(&engine.new_index("logs", b"{}").unwrap())
        .unwrap();
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    for id in ["1", "2"] {
        shard
            .write(id, |_| Ok(Change::Index("{}".to_owned())))
            .unwrap();
    }
    let records = shard.whole().unwrap().records;
    let (_, store) = engine.repositories().get("r").unwrap();
    layout::write_shard(&store, "s", "logs", 0, records.iter()).unwrap();
    engine
}

fn of() -> Searchable {
    Searchable {
        repository: "r".to_owned(),
        snapshot: "s".to_owned(),
        snapshot_uuid: "u".to_owned(),
        index: "logs".to_owned(),
    }
}

/// Creates `cold`, searched from the snapshot.
fn cold(engine: &Engine) -> Arc<Shard> {
    let mut settings = json!({});
    for (key, value) in of().render() {
        settings[key] = value;
    }
    let body = json!({"settings": {"index": settings}}).to_string();
    engine
        .create_index(&index_from("cold", body.as_bytes()).unwrap())
        .unwrap();
    engine.index_for("cold", "1").unwrap().1
}

#[test]
fn an_index_is_read_from_its_snapshot() {
    let dir = TempDir::new().unwrap();
    let engine = node(dir.path());
    engine
        .build_searchable(&of(), 1, &Mappings::default())
        .unwrap();
    let shard = cold(&engine);
    assert_eq!(shard.get("2").unwrap().unwrap().seq_no, 1);
    assert_eq!(shard.searcher().num_docs(), 2);
    let segments: u64 = shard.segments().unwrap().iter().map(|s| s.bytes).sum();
    assert!(shard.size_on_disk() > segments);
    let uuid = engine.catalog().get("cold").unwrap().uuid;
    let own = dir.path().join("indices").join(&uuid);
    assert!(!own.join("tantivy").exists());
    assert!(engine.is_searchable(&uuid) && !engine.is_searchable("other"));
    assert!(engine.cache_stats().used > 0);
    let created = engine.new_index(
        "mine",
        br#"{"settings":{"index.store.type":"remote_snapshot"}}"#,
    );
    assert!(created.is_err());
}

#[test]
fn a_snapshot_without_segments_cannot_be_searched() {
    let dir = TempDir::new().unwrap();
    let engine = node(dir.path());
    let mut settings = json!({});
    for (key, value) in of().render() {
        settings[key] = value;
    }
    let body = json!({"settings": {"index": settings}}).to_string();
    engine
        .create_index(&index_from("cold", body.as_bytes()).unwrap())
        .unwrap();
    let refused = engine.index_for("cold", "1").unwrap_err().reason;
    assert_eq!(
        refused,
        "repository [r] has no segments of shard [0] of [logs] in snapshot [s]"
    );
}

#[test]
fn a_failed_build_leaves_nothing_on_the_disk() {
    let dir = TempDir::new().unwrap();
    let engine = node(dir.path());
    let chunks = dir.path().join("repo/r/_blobs");
    fs::remove_dir_all(chunks).unwrap();
    assert!(
        engine
            .build_searchable(&of(), 1, &Mappings::default())
            .is_err()
    );
    let builds = engine.repositories().cache.builds();
    assert_eq!(fs::read_dir(builds).map_or(0, Iterator::count), 0);
}

#[test]
fn a_snapshot_in_use_is_not_deleted() {
    let dir = TempDir::new().unwrap();
    let engine = node(dir.path());
    assert!(engine.check_unused("r", "s").is_ok());
    engine
        .build_searchable(&of(), 1, &Mappings::default())
        .unwrap();
    cold(&engine);
    for (repository, names) in [("r", "t"), ("q", "s")] {
        assert!(engine.check_unused(repository, names).is_ok(), "{names}");
    }
    assert_eq!(
        engine.check_unused("r", "t,s").unwrap_err().reason,
        "[r:[t, s]] These remote snapshots are backing some indices and hence can't be deleted! No snapshots were \
         deleted."
    );
}
