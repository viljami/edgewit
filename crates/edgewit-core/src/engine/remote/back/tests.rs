use std::{collections::HashSet, sync::Arc};

use tempfile::TempDir;

use super::*;
use crate::{
    engine::remote::tests::{engine, lose_the_shards, node, put},
    shard::{Change, PrimaryTerms, Shard},
};

fn source(shard: &Shard, id: &str) -> Option<String> {
    shard.get(id).unwrap().map(|doc| doc.source)
}

#[test]
fn a_lost_shard_comes_back_with_every_acknowledged_write() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    for id in ["1", "2", "3"] {
        put(&shard, id);
    }
    shard.refresh().unwrap();
    shard.back_up().unwrap();
    // After the uploaded commit: a new document, a change and a delete.
    put(&shard, "4");
    shard
        .write("2", |_| Ok(Change::Index("{\"n\":2}".to_owned())))
        .unwrap();
    shard.write("3", |_| Ok(Change::Delete)).unwrap();

    let (engine, shard) = lose_the_shards(&dir, engine, shard);
    assert_eq!(shard.searcher().num_docs(), 3);
    assert_eq!(source(&shard, "2").as_deref(), Some("{\"n\":2}"));
    assert_eq!(source(&shard, "3"), None);
    let next = shard.write("4", |doc| {
        assert_eq!(doc.unwrap().version, 1);
        Ok(Change::Index("{}".to_owned()))
    });
    assert_eq!(next.unwrap().seq_no, 6);

    // And again from what the shard that came back uploaded.
    let (_engine, shard) = lose_the_shards(&dir, engine, shard);
    assert_eq!(shard.searcher().num_docs(), 3);
    assert_eq!(shard.get("4").unwrap().unwrap().version, 2);
    assert!(
        !dir.path()
            .join("indices")
            .join(&meta.uuid)
            .join("partial")
            .exists()
    );
}

#[test]
fn a_shard_its_repository_cannot_give_back_does_not_open_empty() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    put(&shard, "1");
    shard.refresh().unwrap();
    shard.back_up().unwrap();
    let data = dir
        .path()
        .join("repo/segs")
        .join(&meta.uuid)
        .join("0/segments/data");
    let part = fs::read_dir(&data)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("0");
    let kept = fs::read(&part).unwrap();
    fs::remove_file(&part).unwrap();
    drop((engine, shard));
    fs::remove_dir_all(dir.path().join("indices")).unwrap();

    let engine = node(dir.path());
    engine.recover().unwrap();
    assert!(engine.index_for("logs", "1").is_err());
    assert!(
        engine.index_for("logs", "1").is_err(),
        "nor the second time"
    );
    fs::write(&part, kept).unwrap();
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    assert_eq!(shard.searcher().num_docs(), 1);
}

/// A node that holds every primary, in a term that starts from the repositories.
#[derive(Debug)]
struct Restores(u64);

impl PrimaryTerms for Restores {
    fn primary_term(&self, _: &str, _: u32) -> u64 {
        self.0
    }

    fn leads(&self, _: &str, _: u32) -> Option<u64> {
        Some(self.0)
    }

    fn restores(&self, _: &str, _: u32) -> Option<u64> {
        Some(self.0)
    }
}

/// Runs a node in `dir` until it has two documents, then leaves it with the files it had with one.
fn with_a_stale_copy(dir: &TempDir) -> IndexMeta {
    let (engine, meta, shard) = engine(dir.path());
    let (files, stale) = (dir.path().join("indices"), dir.path().join("stale"));
    put(&shard, "1");
    drop((engine, shard));
    fs::rename(&files, &stale).unwrap();
    let engine = node(dir.path());
    engine.recover().unwrap();
    let (_, shard) = engine.index_for("logs", "2").unwrap();
    put(&shard, "2");
    drop((engine, shard));
    fs::remove_dir_all(&files).unwrap();
    fs::rename(&stale, &files).unwrap();
    meta
}

#[test]
fn a_restored_primary_replaces_the_files_here_once() {
    let dir = TempDir::new().unwrap();
    let meta = with_a_stale_copy(&dir);
    let mut at = None;
    for docs in [2, 3] {
        let engine = node(dir.path());
        engine.set_primary_terms(Arc::new(Restores(2)));
        engine.recover().unwrap();
        let (_, shard) = engine.index_for("logs", "1").unwrap();
        assert_eq!(shard.searcher().num_docs(), docs);
        put(&shard, "3");
        let restored = engine.restored_at(&meta, 0);
        assert!(restored.is_some());
        assert_eq!(*at.get_or_insert(restored), restored);
    }
}

#[test]
fn an_open_copy_closes_when_its_primary_is_restored_here() {
    let dir = TempDir::new().unwrap();
    with_a_stale_copy(&dir);
    let engine = node(dir.path());
    engine.recover().unwrap();
    engine.index_for("logs", "1").unwrap();
    engine.close_replaced();
    assert_eq!(engine.open_shards(), 1, "nothing is restored");
    engine.set_primary_terms(Arc::new(Restores(2)));
    engine.close_replaced();
    assert_eq!(engine.open_shards(), 0);
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    assert_eq!(shard.searcher().num_docs(), 2);
    engine.close_replaced();
    assert_eq!(engine.open_shards(), 1, "this one was restored");
}

#[test]
fn a_closed_index_is_restored_over_its_damaged_files() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    put(&shard, "1");
    drop(shard);
    engine.close("logs").unwrap();
    assert_eq!(engine.restored_at(&meta, 0), None);
    fs::write(engine.shard_dir(&meta, 0).join("tantivy/meta.json"), "{").unwrap();
    engine.restore(&meta).unwrap();
    assert!(engine.restored_at(&meta, 0).is_some());
    engine.open("logs").unwrap();
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    assert_eq!(shard.searcher().num_docs(), 1);
}

#[test]
fn a_lost_shard_comes_back_before_a_request_needs_it() {
    let dir = TempDir::new().unwrap();
    let (engine, _, shard) = engine(dir.path());
    put(&shard, "1");
    drop((engine, shard));
    let start = || {
        let engine = node(dir.path());
        engine.recover().unwrap();
        engine
    };
    let engine = start();
    let open = engine.open_shards();
    engine.bring_all_back();
    assert_eq!(engine.open_shards(), open, "its files are here");
    drop(engine);
    fs::remove_dir_all(dir.path().join("indices")).unwrap();
    let engine = start();
    assert_eq!(engine.open_shards(), 0);
    engine.set_local_shards(Some(HashSet::new()));
    engine.bring_all_back();
    assert_eq!(engine.open_shards(), 0, "another node's");
    engine.set_local_shards(None);
    engine.bring_all_back();
    assert_eq!(engine.open_shards(), 1);
}
