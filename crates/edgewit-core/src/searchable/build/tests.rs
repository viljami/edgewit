use tempfile::TempDir;

use super::*;
use crate::{
    snapshot::store::FsStore,
    wal::{Op, Record},
};

fn record(seq_no: u64) -> Record {
    Record {
        seq_no,
        version: 1,
        op: Op::Index,
        id: format!("d{seq_no}"),
        source: Some(format!(r#"{{"n":{seq_no}}}"#)),
        routing: None,
    }
}

/// The repository, a snapshot's index with `records` in shard 0, and where to build.
fn snapshot(dir: &TempDir, records: &[Record]) -> (Arc<dyn Store>, Searchable, PathBuf) {
    let store: Arc<dyn Store> = Arc::new(FsStore::new(&dir.path().join("repo")));
    layout::write_shard(&store, "monday", "logs", 0, records).unwrap();
    let of = Searchable {
        repository: "nightly".to_owned(),
        snapshot: "monday".to_owned(),
        snapshot_uuid: "u1".to_owned(),
        index: "logs".to_owned(),
    };
    (store, of, dir.path().join("build"))
}

const MEMORY: usize = 15 << 20;

#[test]
fn a_shard_becomes_one_segment_beside_its_snapshot() {
    let dir = TempDir::new().unwrap();
    // More than one batch of chunks, the last operation not the last written.
    let mut records: Vec<Record> = (0..20_000).map(record).collect();
    records.reverse();
    let (store, of, build_in) = snapshot(&dir, &records);
    build(&store, &of, 0, &Mappings::default(), (&build_in, MEMORY)).unwrap();
    let commit = of
        .segments(Arc::clone(&store), 0)
        .latest()
        .unwrap()
        .unwrap();
    assert_eq!(commit.seq_no, 20_000);
    let terms = commit.files.iter().filter(|file| {
        file.name
            .rsplit_once('.')
            .is_some_and(|(_, kind)| kind == "term")
    });
    assert_eq!(terms.count(), 1);
    assert!(!build_in.exists());
    assert!(dir.path().join("repo/_searchable/u1/logs/0").is_dir());
}

#[test]
fn segments_that_are_there_are_not_made_again() {
    let dir = TempDir::new().unwrap();
    let (store, of, build_in) = snapshot(&dir, &[record(0)]);
    build(&store, &of, 0, &Mappings::default(), (&build_in, MEMORY)).unwrap();
    let first = of.segments(Arc::clone(&store), 0).latest().unwrap();
    build(&store, &of, 0, &Mappings::default(), (&build_in, MEMORY)).unwrap();
    assert_eq!(of.segments(Arc::clone(&store), 0).latest().unwrap(), first);
    assert!(!build_in.exists());
}

#[test]
fn a_shard_a_partial_snapshot_lacks_is_empty() {
    let dir = TempDir::new().unwrap();
    let (store, of, build_in) = snapshot(&dir, &[record(0)]);
    build(&store, &of, 1, &Mappings::default(), (&build_in, MEMORY)).unwrap();
    let commit = of.segments(store, 1).latest().unwrap().unwrap();
    assert_eq!((commit.seq_no, commit.files.len()), (0, 0));
}
