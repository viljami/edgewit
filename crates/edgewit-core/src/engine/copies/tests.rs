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

/// An engine that has just started over the indices `a0` to `a9`, each with one document and nothing to replay.
fn started_again(dir: &std::path::Path) -> (Engine, Vec<IndexMeta>) {
    let first = three_shards(dir);
    let names = (0..10).map(|n| format!("a{n}"));
    let metas: Vec<IndexMeta> = names.map(|name| IndexMeta::new(&name).unwrap()).collect();
    for meta in &metas {
        first.catalog().create(meta.clone()).unwrap();
        let (_, shard) = first.index_for(&meta.name, "1").unwrap();
        let index = |_: Option<&_>| Ok(crate::shard::Change::Index("{}".to_owned()));
        shard.write("1", index).unwrap();
    }
    first.commit_all().unwrap();
    drop(first);
    let catalog = std::sync::Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15_000_000);
    engine.recover().unwrap();
    assert_eq!(engine.open_shards(), 0);
    (engine, metas)
}

#[test]
fn a_request_on_many_indices_opens_those_with_files() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, metas) = started_again(dir.path());
    let indices = engine.catalog().list();
    assert_eq!(indices.len(), 11, "[logs] was never written to");

    engine.open_together(&indices, |uuid, number| engine.holds(uuid, number));

    assert_eq!(engine.open_shards(), metas.len());
    for meta in &metas {
        assert_eq!(docs(&engine, meta), 1);
    }
}

#[test]
fn an_index_that_takes_long_to_open_holds_up_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, metas) = started_again(dir.path());
    let (slow, others) = metas.split_first().unwrap();
    let (opened, some) = std::sync::mpsc::channel();

    std::thread::scope(|scope| {
        let opening = engine.gates.of(&slow.uuid);
        // Two indices may share a gate, but hardly all of them.
        for meta in others {
            let (engine, opened) = (&engine, opened.clone());
            scope.spawn(move || opened.send(docs(engine, meta)));
        }
        let first = some.recv_timeout(std::time::Duration::from_secs(10));
        drop(opening);
        assert_eq!(first, Ok(1));
    });
}

/// The searchable documents of the shards of `meta` that have files.
fn docs(engine: &Engine, meta: &IndexMeta) -> u64 {
    let shards = engine.written(meta).unwrap();
    shards
        .iter()
        .map(|(_, shard)| shard.searcher().num_docs())
        .sum()
}
