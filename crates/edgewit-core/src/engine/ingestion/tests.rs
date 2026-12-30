use std::path::Path;

use serde_json::json;

use super::*;
use crate::ingestion::Next;
use crate::{catalog::Catalog, engine::index_from};

fn engine(dir: &Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    engine
}

/// An index of two shards that reads a stream.
fn index() -> IndexMeta {
    let body = json!({"settings": {
        "index.number_of_shards": 2,
        "index.replication.type": "SEGMENT",
        "index.ingestion_source.type": "kafka",
    }});
    index_from("i", body.to_string().as_bytes()).unwrap()
}

fn before(offset: i64) -> Position {
    Position::before(Next::Offset(offset))
}

#[test]
fn each_shard_keeps_its_own_position() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let meta = index();
    engine.create_index(&meta).unwrap();
    for number in [0, 1] {
        engine.shard_of(&meta, number).unwrap();
        assert_eq!(engine.position(&meta, number).unwrap(), None);
    }
    engine.keep_position(&meta, 0, &before(5)).unwrap();
    engine.keep_position(&meta, 1, &before(6)).unwrap();
    drop(engine);
    let engine = self::engine(dir.path());
    let kept = [0, 1].map(|number| engine.position(&meta, number).unwrap());
    assert_eq!(kept, [5, 6].map(|offset| Some(before(offset))));
}

#[test]
fn a_deleted_index_does_not_come_back_for_its_position() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let meta = index();
    engine.keep_position(&meta, 0, &before(5)).unwrap();
    assert_eq!(engine.position(&meta, 0).unwrap(), None);
}

#[test]
fn a_pause_outlives_the_node() {
    let dir = tempfile::tempdir().unwrap();
    let names = ["i".to_owned()];
    let is_paused = |engine: &Engine| engine.catalog().get("i").unwrap().ingestion_paused;
    let first = engine(dir.path());
    first.create_index(&index()).unwrap();
    assert!(!is_paused(&first));
    first.pause_ingestion(&names).unwrap();
    drop(first);
    let second = engine(dir.path());
    assert!(is_paused(&second));
    let places = BTreeMap::from([(1, Start::Offset("5".to_owned()))]);
    second.resume_ingestion(&names, &places).unwrap();
    assert!(!is_paused(&second));
    drop(second);
    let resumed = engine(dir.path())
        .catalog()
        .get("i")
        .unwrap()
        .ingestion_resumed;
    assert_eq!(
        resumed.place(1, 0),
        Some((1, Start::Offset("5".to_owned())))
    );
}

#[test]
fn a_cluster_with_a_node_that_reads_no_streams_makes_no_such_index() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.set_reads_streams(false);
    let refused = engine.create_index(&index()).unwrap_err();
    assert!(
        refused.reason.contains("until every node"),
        "{}",
        refused.reason
    );
    assert!(!engine.catalog().contains("i"));
    engine
        .create_index(&IndexMeta::new("plain").unwrap())
        .unwrap();
    engine.set_reads_streams(true);
    engine.create_index(&index()).unwrap();
}
