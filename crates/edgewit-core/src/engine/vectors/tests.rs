use std::sync::Arc;

use rstest::rstest;
use serde_json::json;

use super::{STEP, paths, warm};
use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    shard::Change,
};

/// An engine with the index `a`, whose `v` holds 600 vectors of 4 numbers, with sketches, and `o.v` 600 without. A number
/// below 0 needs a column of another type.
fn engine(dir: &std::path::Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    let sketched = json!({"type": "knn_vector", "dimension": 4, "mode": "on_disk"});
    let plain = json!({"type": "knn_vector", "dimension": 4});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {
        "v": sketched, "k": {"type": "keyword"}, "o": {"properties": {"v": plain}}, "empty": plain
    }}});
    let body = CreateBody::parse(body.to_string().as_bytes()).unwrap();
    let meta = IndexMeta {
        settings: body.settings,
        mappings: body.mappings,
        ..IndexMeta::new("a").unwrap()
    };
    engine.catalog().create(meta).unwrap();
    let shard = engine.index_for("a", "0").unwrap().1;
    for id in 0..600 {
        let source = json!({"v": [id, -1, 2, -3], "k": "x", "o": {"v": [id, 1, 2, 3]}}).to_string();
        let written = shard.write(&id.to_string(), |_| Ok(Change::Index(source)));
        written.unwrap();
    }
    engine.refresh("a").unwrap();
    engine
}

/// Two numbers of 32 bits are kept as one of 64.
#[rstest]
#[case::vectors("v", 1200)]
#[case::above_zero("o.v", 1200)]
#[case::without_any("empty", 0)]
#[case::missing("none", 0)]
fn a_number_of_each_page_is_read(#[case] path: &str, #[case] kept: usize) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let searcher = engine.index_for("a", "0").unwrap().1.searcher();
    let readers = searcher.segment_readers().iter();
    let read: usize = readers.map(|reader| warm(reader, path).unwrap()).sum();
    assert_eq!(read, kept.div_ceil(STEP));
}

#[test]
fn every_copy_is_read_with_the_sketches() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let meta = engine.catalog().get("a").unwrap();
    assert_eq!(paths(&meta), ["empty", "o.v", "v.sketch", "v"]);
    let ran = engine.warm_vectors("a").unwrap();
    assert_eq!((ran.done, ran.failed.len()), (1, 0));
    assert!(engine.warm_vectors("none").is_err());
}
