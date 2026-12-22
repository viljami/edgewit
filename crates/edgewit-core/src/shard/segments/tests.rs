use std::path::Path;

use super::super::{Change, Shard};
use crate::wal::{Op, Record};

const MEMORY: usize = 15 << 20;

fn open(dir: &Path) -> Shard {
    Shard::open(dir, MEMORY, &crate::mapping::Mappings::default()).unwrap()
}

/// Indexes `id` on `primary` and returns the WAL record a replica gets for it.
fn index(primary: &Shard, id: &str, source: &str) -> Record {
    let owned = source.to_owned();
    let written = primary.write(id, |_| Ok(Change::Index(owned))).unwrap();
    Record {
        seq_no: written.seq_no,
        op: Op::Index,
        id: id.to_owned(),
        version: written.version,
        source: Some(source.to_owned()),
        routing: None,
    }
}

/// A replica in `dir` that follows its primary's segments.
fn follower(dir: &Path) -> Shard {
    let replica = open(dir);
    replica.follow(true).unwrap();
    replica
}

/// Copies `primary`'s last commit to `replica` as segment replication does; returns the files copied.
fn copy(primary: &Shard, replica: &Shard) -> Vec<String> {
    let point = primary.commit_point().unwrap();
    let Some(missing) = replica.missing_files(&point) else {
        return Vec::new();
    };
    for name in &missing {
        let mut bytes = Some(primary.read_segment_file(name, 0, u64::MAX).unwrap());
        replica
            .copy_segment_file(name, || Ok(bytes.take()))
            .unwrap();
    }
    replica.install(&point).unwrap();
    missing
}

fn searched(shard: &Shard) -> u64 {
    shard.searcher().num_docs()
}

#[test]
fn a_following_replica_holds_writes_without_indexing_them() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let records = vec![
        index(&primary, "a", r#"{"n":1}"#),
        index(&primary, "b", r#"{"n":2}"#),
    ];

    assert_eq!(replica.apply_replicated(&records, 1).unwrap(), 2);
    replica.refresh().unwrap();

    assert_eq!(searched(&replica), 0);
    assert_eq!(replica.get("a").unwrap().unwrap().source, r#"{"n":1}"#);
}

#[test]
fn a_following_replica_searches_the_primary_commit_it_copied() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let records = vec![index(&primary, "a", "{}"), index(&primary, "b", "{}")];
    replica.apply_replicated(&records, 1).unwrap();
    primary.refresh().unwrap();

    assert!(!copy(&primary, &replica).is_empty());

    assert_eq!(searched(&replica), 2);
    assert_eq!(replica.checkpoint(), (1, 2));
    assert!(copy(&primary, &replica).is_empty(), "the same commit twice");
}

#[test]
fn only_new_segment_files_are_copied() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    replica
        .apply_replicated(&[index(&primary, "a", "{}")], 1)
        .unwrap();
    primary.refresh().unwrap();
    let first = copy(&primary, &replica);
    replica
        .apply_replicated(&[index(&primary, "b", "{}")], 1)
        .unwrap();
    primary.refresh().unwrap();

    let second = copy(&primary, &replica);

    assert!(
        second.iter().all(|name| !first.contains(name)),
        "{first:?} then {second:?}"
    );
    assert_eq!(searched(&replica), 2);
}

#[test]
fn a_replica_that_takes_over_indexes_the_writes_its_copy_lacked() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    replica
        .apply_replicated(&[index(&primary, "a", "{}")], 1)
        .unwrap();
    primary.refresh().unwrap();
    copy(&primary, &replica);
    replica
        .apply_replicated(&[index(&primary, "late", "{}")], 1)
        .unwrap();
    drop(primary);

    replica.follow(false).unwrap();
    replica.refresh().unwrap();

    assert_eq!(searched(&replica), 2);
    assert_eq!(replica.checkpoint().1, 2);
}

#[test]
fn a_restarted_replica_replays_the_writes_its_copy_lacked() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    replica
        .apply_replicated(&[index(&primary, "a", "{}")], 1)
        .unwrap();
    primary.refresh().unwrap();
    copy(&primary, &replica);
    replica
        .apply_replicated(&[index(&primary, "late", "{}")], 1)
        .unwrap();
    drop(replica);

    let reopened = open(b.path());

    assert_eq!(searched(&reopened), 2);
    assert!(reopened.get("late").unwrap().is_some());
}

#[test]
fn a_primary_reads_only_files_of_its_last_commit() {
    let dir = tempfile::tempdir().unwrap();
    let primary = open(dir.path());
    index(&primary, "a", "{}");
    primary.refresh().unwrap();

    let refused = ["meta.json", "../escape", "nothing.idx"]
        .map(|name| primary.read_segment_file(name, 0, 10).is_err());

    assert_eq!(refused, [true; 3]);
}
