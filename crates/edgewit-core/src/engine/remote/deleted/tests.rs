use std::{fs, path::Path};

use tempfile::TempDir;

use super::*;
use crate::{
    engine::remote::tests::{engine, put},
    shard::Change,
};

/// How many of the repositories `segs` and `logs` hold the index `uuid`.
fn left(dir: &Path, uuid: &str) -> usize {
    let holds = |name: &&str| dir.join("repo").join(name).join(uuid).exists();
    ["segs", "logs"].into_iter().filter(holds).count()
}

#[test]
fn a_deleted_index_leaves_its_repositories_once_it_is_gone_for_good() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    put(&shard, "1");
    engine.delete_indices("logs").unwrap();
    engine.clear_repositories(|_| false);
    assert_eq!(left(dir.path(), &meta.uuid), 2);
    engine.clear_repositories(|uuid| uuid == meta.uuid);
    assert_eq!(left(dir.path(), &meta.uuid), 0);

    // A request that still holds the shard uploads nothing.
    let late = shard.write("2", |_| Ok(Change::Index("{}".to_owned())));
    assert!(late.is_err());
    shard.back_up().unwrap();
    assert_eq!(left(dir.path(), &meta.uuid), 0);
}

#[test]
fn an_index_whose_deletion_failed_keeps_its_files() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    put(&shard, "1");
    drop(shard);
    engine.delete_indices("logs").unwrap();
    // As a cluster that does not commit the deletion puts it back.
    engine.create_index(&meta).unwrap();
    engine.clear_repositories(|_| true);
    assert_eq!(left(dir.path(), &meta.uuid), 2);
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    assert!(shard.get("1").unwrap().is_some());
    engine.delete_indices("logs").unwrap();
    engine.clear_repositories(|_| true);
    assert_eq!(left(dir.path(), &meta.uuid), 0);
}

#[test]
fn a_node_removes_the_primaries_of_an_index_another_node_deleted() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    put(&shard, "1");
    engine.forget_indices(std::slice::from_ref(&meta.uuid));
    let uuid = meta.uuid.clone();
    engine.delete_indices("logs").unwrap();
    assert!(
        engine.repositories.deleted.lock()[0]
            .repositories
            .is_empty()
    );
    engine.repositories.deleted.lock().pop();
    engine.clear_repositories(|_| true);
    let shard_left = |name: &str| dir.path().join("repo").join(name).join(&uuid).join("0");
    for part in [
        shard_left("segs").join("segments"),
        shard_left("logs").join("translog"),
    ] {
        assert!(!part.exists(), "{}", part.display());
    }
}

#[test]
fn a_removal_is_tried_again_and_not_for_ever() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    put(&shard, "1");
    engine.delete_indices("logs").unwrap();
    let segs = dir.path().join("repo/segs");
    let kept = dir.path().join("kept");
    fs::rename(&segs, &kept).unwrap();
    fs::write(&segs, "not a directory").unwrap();
    engine.clear_repositories(|_| true);
    assert_eq!(engine.repositories.deleted.lock().len(), 1);
    fs::remove_file(&segs).unwrap();
    fs::rename(&kept, &segs).unwrap();
    engine.clear_repositories(|_| true);
    assert_eq!(left(dir.path(), &meta.uuid), 0);
    assert!(engine.repositories.deleted.lock().is_empty());

    engine.repositories.deleted.add(Index {
        uuid: "gone".to_owned(),
        shards: Vec::new(),
        repositories: vec!["missing".to_owned()],
        tries: TRIES - 2,
    });
    engine.clear_repositories(|_| true);
    assert_eq!(engine.repositories.deleted.lock().len(), 1);
    engine.clear_repositories(|_| true);
    assert!(engine.repositories.deleted.lock().is_empty());
}
