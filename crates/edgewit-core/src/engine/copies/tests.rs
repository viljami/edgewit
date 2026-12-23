use std::io;

use super::*;
use crate::catalog::Catalog;

/// An engine with the index `logs` of three shards.
fn three_shards(dir: &std::path::Path) -> Engine {
    let catalog = std::sync::Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15_000_000);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.settings.number_of_shards = 3;
    engine.catalog().create(meta).unwrap();
    engine
}

#[test]
fn a_copy_that_fails_stops_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let engine = three_shards(dir.path());
    let calls = std::cell::Cell::new(0);

    let ran = engine
        .on_copies("logs", |_| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Err(io::Error::other("the disk is gone"))
            } else {
                Ok(())
            }
        })
        .unwrap();

    assert_eq!((calls.get(), ran.done, ran.failed.len()), (3, 2, 1));
    let failed = &ran.failed[0];
    assert_eq!((failed.index.as_str(), failed.shard), ("logs", 0));
    assert_eq!(failed.error.reason, "the disk is gone");
}

#[test]
fn an_index_deleted_meanwhile_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let engine = three_shards(dir.path());

    let ran = engine
        .on_copies("logs", |_| {
            let _ = engine.delete_indices("logs");
            Err(io::Error::other("its files are gone"))
        })
        .unwrap();

    assert!(ran.indices.is_empty(), "{ran:?}");
    assert_eq!((ran.done, ran.failed.len()), (0, 0), "{ran:?}");
}

#[test]
fn an_index_without_a_copy_here_is_still_named() {
    let dir = tempfile::tempdir().unwrap();
    let engine = three_shards(dir.path());
    engine.set_local_shards(Some(std::collections::HashSet::new()));

    let ran = engine.refresh("logs").unwrap();

    assert_eq!((ran.indices.len(), ran.done), (1, 0));
}
