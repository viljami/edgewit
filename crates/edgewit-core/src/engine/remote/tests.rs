use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use rstest::rstest;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    catalog::Catalog,
    settings::remote_store::RemoteStore,
    shard::{Change, PrimaryTerms},
    snapshot::store::FsStore,
};

/// A node whose indices are kept in the repositories `segs` and `logs`, not recovered yet.
pub(super) fn node(dir: &Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    catalog.keep_in(RemoteStore {
        segments: "segs".to_owned(),
        translog: "logs".to_owned(),
    });
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.repositories().allow(vec![dir.join("repo")]);
    let system = ["segs", "logs"].map(|name| {
        let repository = json!({"type": "fs", "settings": {"location": name}});
        (name.to_owned(), serde_json::from_value(repository).unwrap())
    });
    engine.repositories().set_system(system.into()).unwrap();
    engine
}

/// A node, and the primary of its index `logs`.
pub(super) fn engine(dir: &Path) -> (Engine, IndexMeta, Arc<Shard>) {
    let engine = node(dir);
    engine.recover().unwrap();
    engine
        .create_index(&engine.new_index("logs", b"{}").unwrap())
        .unwrap();
    let (meta, shard) = engine.index_for("logs", "1").unwrap();
    (engine, meta, shard)
}

pub(super) fn put(shard: &Shard, id: &str) {
    shard
        .write(id, |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();
}

/// The `_seq_no` of the newest commit in the repository.
fn uploaded(dir: &Path, meta: &IndexMeta) -> Option<u64> {
    let store = Arc::new(FsStore::new(&dir.join("repo/segs")));
    let latest = Segments::new(store, &meta.uuid, 0).latest().unwrap();
    latest.map(|manifest| manifest.seq_no)
}

#[test]
fn a_new_index_is_kept_in_the_repositories() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, _) = engine(dir.path());
    let shown = &crate::render::index(&meta)["settings"]["index"];
    assert_eq!(shown["replication"]["type"], "SEGMENT");
    assert_eq!(
        shown["remote_store"],
        json!({
            "enabled": "true",
            "segment": {"repository": "segs"},
            "translog": {"repository": "logs"},
        })
    );
    let documents = br#"{"settings": {"replication.type": "DOCUMENT"}}"#;
    assert!(engine.new_index("other", documents).is_err());
}

#[test]
fn each_commit_is_uploaded_once() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    let back_up = || {
        for (_, shard) in engine.backed_up() {
            shard.back_up().unwrap();
        }
        shard.backup_stats().unwrap().unwrap().commits
    };
    let first = back_up();
    assert_eq!((uploaded(dir.path(), &meta), first.succeeded), (Some(0), 1));
    assert_eq!(back_up().succeeded, 1, "nothing changed");
    put(&shard, "1");
    assert_eq!(back_up().succeeded, 1, "not committed yet");

    shard.refresh().unwrap();
    let second = back_up();
    assert_eq!(
        (uploaded(dir.path(), &meta), second.succeeded),
        (Some(1), 2)
    );
    assert!(second.last_success.is_some() && second.last_bytes > 0);
    assert_eq!(
        second.succeeded_bytes,
        first.succeeded_bytes + second.last_bytes
    );
}

#[test]
fn a_failed_upload_is_tried_again_after_a_while() {
    let dir = TempDir::new().unwrap();
    let (_, meta, shard) = engine(dir.path());
    // A file where the shard's directory should be.
    let blocked = dir.path().join("repo/segs").join(&meta.uuid);
    fs::write(&blocked, "").unwrap();
    assert!(shard.back_up().is_err());
    let stats = shard.backup_stats().unwrap().unwrap().commits;
    assert_eq!(
        (stats.succeeded, stats.failed, stats.failed_in_a_row),
        (0, 1, 1)
    );

    fs::remove_file(&blocked).unwrap();
    shard.back_up().unwrap();
    assert_eq!(uploaded(dir.path(), &meta), None, "too early");
    std::thread::sleep(Duration::from_millis(1100));
    shard.back_up().unwrap();
    assert_eq!(uploaded(dir.path(), &meta), Some(0));
    let stats = shard.backup_stats().unwrap().unwrap().commits;
    assert_eq!(
        (stats.succeeded, stats.failed, stats.failed_in_a_row),
        (1, 1, 0)
    );
}

/// The `_seq_no`s in the log after the newest commit, and that commit's term and `_seq_no`.
fn logged(dir: &Path, meta: &IndexMeta) -> (Vec<u64>, (u64, u64)) {
    let store = |name: &str| Arc::new(FsStore::new(&dir.join("repo").join(name)));
    let commit = Segments::new(store("segs"), &meta.uuid, 0).latest();
    let commit = commit.unwrap().unwrap();
    let records = Log::new(store("logs"), &meta.uuid, 0)
        .since(&commit)
        .unwrap();
    let seq_nos = records.0.iter().map(|record| record.seq_no).collect();
    (seq_nos, (commit.term, commit.seq_no))
}

#[test]
fn an_acknowledged_write_is_in_the_repositories() {
    let dir = TempDir::new().unwrap();
    let (_, meta, shard) = engine(dir.path());
    put(&shard, "1");
    put(&shard, "2");
    let (records, (_, held)) = logged(dir.path(), &meta);
    assert_eq!(
        (records, held),
        (vec![1], 1),
        "the first write came with a commit"
    );

    shard.refresh().unwrap();
    shard.back_up().unwrap();
    assert_eq!(logged(dir.path(), &meta), (vec![], (1, 2)));
    let logs = FsStore::new(&dir.path().join("repo/logs"));
    assert!(
        crate::snapshot::store::Store::list(&logs, "")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_write_the_repository_refuses_is_not_acknowledged() {
    let dir = TempDir::new().unwrap();
    let (_, meta, shard) = engine(dir.path());
    put(&shard, "1");
    let logs = dir.path().join("repo/logs").join(&meta.uuid);
    fs::remove_dir_all(&logs).unwrap();
    fs::write(&logs, "").unwrap();
    let write = |id: &str| shard.write(id, |_| Ok(Change::Index("{}".to_owned())));
    assert!(write("2").is_err());
    fs::remove_file(&logs).unwrap();
    write("3").unwrap();
    let records = shard.backup_stats().unwrap().unwrap().records;
    assert_eq!((records.succeeded, records.failed), (2, 1));
    assert_eq!(logged(dir.path(), &meta).0, [2]);
}

#[test]
fn writes_at_once_are_each_logged() {
    let dir = TempDir::new().unwrap();
    let (_, meta, shard) = engine(dir.path());
    std::thread::scope(|scope| {
        for writer in 0..8 {
            let shard = &shard;
            scope.spawn(move || (0..20).for_each(|n| put(shard, &format!("{writer}-{n}"))));
        }
    });
    let (records, (_, held)) = logged(dir.path(), &meta);
    let expected: Vec<u64> = (held..160).collect();
    assert_eq!(records, expected);
}

/// This node leads every shard, in this term.
#[derive(Debug)]
struct Leads(AtomicU64);

impl PrimaryTerms for Leads {
    fn primary_term(&self, _: &str, _: u32) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn leads(&self, uuid: &str, number: u32) -> Option<u64> {
        Some(self.primary_term(uuid, number))
    }
}

/// What an earlier term logged is in the first commit of the next, however that term starts.
#[rstest]
#[case::by_a_write(true)]
#[case::by_a_commit(false)]
fn a_new_primary_term_starts_with_everything_before_it(#[case] write: bool) {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    let leads = Arc::new(Leads(AtomicU64::new(1)));
    engine.set_primary_terms(leads.clone());
    put(&shard, "1");
    put(&shard, "2");
    assert_eq!(logged(dir.path(), &meta), (vec![1], (1, 1)));

    leads.0.store(2, Ordering::SeqCst);
    if write {
        put(&shard, "3");
        assert_eq!(logged(dir.path(), &meta), (vec![], (2, 3)));
    } else {
        shard.back_up().unwrap();
        assert_eq!(logged(dir.path(), &meta), (vec![], (2, 2)));
    }
}

#[test]
fn the_statistics_show_what_is_left_to_upload() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, shard) = engine(dir.path());
    let stats = || shard.backup_stats().unwrap().unwrap();
    put(&shard, "1");
    shard.back_up().unwrap();
    assert_eq!(stats().lag.commits, 0);
    assert_eq!((stats().lag.bytes, stats().brought), (0, None));
    let uploaded = stats().lag.uploaded;
    assert!(uploaded.is_some());

    put(&shard, "2");
    shard.refresh().unwrap();
    let behind = stats().lag;
    assert_eq!((behind.commits, behind.uploaded), (1, uploaded));
    assert!(behind.bytes > 0);
    shard.back_up().unwrap();
    let after = stats();
    assert_eq!((after.lag.commits, after.lag.bytes), (0, 0));
    assert_eq!(after.commits.last_bytes, behind.bytes);

    put(&shard, "3");
    let records = stats().records.last_bytes;
    let (engine, _shard) = lose_the_shards(&dir, engine, shard);
    let (commit, log) = engine
        .backup_stats(&meta, 0)
        .unwrap()
        .unwrap()
        .brought
        .unwrap();
    assert!(commit.succeeded_bytes > behind.bytes);
    assert_eq!(log.succeeded_bytes, records);
}

/// What a snapshot, a clone or a split keeps of a remote-backed index creates one wherever that is the default.
#[test]
fn a_copy_of_an_index_does_not_name_its_repositories() {
    let dir = TempDir::new().unwrap();
    let (engine, meta, _) = engine(dir.path());
    let body = crate::snapshot::create_body(&meta).to_string();
    let copy = engine.new_index("copy", body.as_bytes()).unwrap();
    assert_eq!(copy.settings.remote_store, None);
    engine.create_index(&copy).unwrap();
    let created = engine.catalog().get("copy").unwrap();
    assert_eq!(created.settings.remote_store, meta.settings.remote_store);
}

/// A node without `dir`'s shards: the same catalog and repositories, and the primary of `logs` it opens.
pub(super) fn lose_the_shards(
    dir: &TempDir,
    engine: Engine,
    shard: Arc<Shard>,
) -> (Engine, Arc<Shard>) {
    drop((engine, shard));
    fs::remove_dir_all(dir.path().join("indices")).unwrap();
    let engine = node(dir.path());
    engine.recover().unwrap();
    let (_, shard) = engine.index_for("logs", "1").unwrap();
    (engine, shard)
}
