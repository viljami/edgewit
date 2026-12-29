use std::{io, path::Path};

use super::super::repair::Repair;
use super::super::{Change, Checkpoint, Shard};
use crate::{
    remote::is_deletes,
    wal::{Op, Record},
};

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

/// Deletes the document of `indexed` on `primary` and returns the WAL record a replica gets for it.
fn delete(primary: &Shard, indexed: &Record) -> Record {
    let written = primary.write(&indexed.id, |_| Ok(Change::Delete)).unwrap();
    Record {
        seq_no: written.seq_no,
        op: Op::Delete,
        version: written.version,
        source: None,
        ..indexed.clone()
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
    copy_in(primary, replica, 1)
}

/// [`copy`] from the primary of `term`.
fn copy_in(primary: &Shard, replica: &Shard, term: u64) -> Vec<String> {
    let point = primary.commit_point().unwrap();
    let Some(missing) = replica.missing_files(&point, term) else {
        return Vec::new();
    };
    for name in &missing {
        let mut bytes = Some(primary.read_segment_file(name, 0, u64::MAX).unwrap());
        replica
            .copy_segment_file(name, || Ok(bytes.take()))
            .unwrap();
    }
    replica.install(&point, term).unwrap();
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
    assert_eq!(replica.checkpoint().term, 1);
    assert_eq!(replica.checkpoint().next_seq_no, 2);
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
    assert_eq!(replica.checkpoint().next_seq_no, 2);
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

/// The log's new segment is whole before the old ones go, so a crash between the two leaves both.
#[test]
fn a_replica_that_crashed_while_it_rewrote_its_log_keeps_the_last_writes() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let first = [index(&primary, "a", "{}")];
    replica.apply_replicated(&first, 1).unwrap();
    primary.refresh().unwrap();
    let late = [
        index(&primary, "late", r#"{"n":1}"#),
        index(&primary, "late", r#"{"n":2}"#),
    ];
    replica.apply_replicated(&late, 1).unwrap();
    let wal = b.path().join("wal");
    let old: Vec<_> = std::fs::read_dir(&wal)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| (std::fs::read(&path).unwrap(), path))
        .collect();
    copy(&primary, &replica);
    drop(replica);
    for (bytes, path) in old {
        std::fs::write(path, bytes).unwrap();
    }

    let reopened = open(b.path());

    let found = reopened.get("late").unwrap().unwrap();
    assert_eq!((found.source.as_str(), found.version), (r#"{"n":2}"#, 2));
    assert_eq!(searched(&reopened), 2);
    assert_eq!(reopened.checkpoint().next_seq_no, 3);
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

/// A copy that indexed the primary's writes until now, such as one opened before the node knew it as a replica.
#[test]
fn a_copy_that_starts_to_follow_takes_segments_despite_writes_it_indexed() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = open(b.path());
    let first = index(&primary, "a", "{}");
    replica.apply_replicated(&[first], 1).unwrap();

    replica.follow(true).unwrap();
    let second = index(&primary, "b", "{}");
    replica.apply_replicated(&[second], 1).unwrap();
    primary.refresh().unwrap();
    copy(&primary, &replica);

    assert_eq!(searched(&replica), 2);
}

/// Records what a primary asks of its replicas.
#[derive(Debug, Default)]
struct Asked(std::sync::Mutex<Vec<&'static str>>);

impl super::super::replica::Replicator for Asked {
    fn replicate(&self, _: &str, _: u32, _: &[Record]) -> Result<u64, crate::error::IndexError> {
        Ok(0)
    }

    fn active_copies(&self, _: &str, _: u32) -> u64 {
        1
    }

    fn refresh(&self, _: &str, _: u32) {
        self.0.lock().unwrap().push("waited for the replicas");
    }

    fn published(&self, _: &str, _: u32) {
        self.0.lock().unwrap().push("told the replicas");
    }
}

#[rstest::rstest]
#[case::segments(true, &["waited for the replicas"])]
#[case::documents(false, &[])]
fn a_refresh_asked_for_waits_for_replicas_that_copy_segments(
    #[case] segments: bool,
    #[case] asked: &[&str],
) {
    let dir = tempfile::tempdir().unwrap();
    let replicas = std::sync::Arc::new(Asked::default());
    let primary = open(dir.path()).with_replication(Some(super::super::replica::Replication {
        uuid: "uuid".to_owned(),
        to: replicas.clone(),
        segments,
    }));
    index(&primary, "1", "{}");

    primary.refresh_asked().unwrap();

    assert_eq!(*replicas.0.lock().unwrap(), asked);
}

/// A primary that commits while it sends a write: the replica gets the write in a segment before its record.
#[test]
fn deletes_that_came_in_a_segment_are_not_taken_as_known() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let mut records = vec![index(&primary, "a", "{}"), index(&primary, "b", "{}")];
    replica.apply_replicated(&records, 1).unwrap();
    records.push(delete(&primary, &records[0]));
    primary.refresh().unwrap();
    copy(&primary, &replica);
    let held = |next_seq_no| Checkpoint {
        term: 1,
        next_seq_no,
        known: true,
    };

    assert_eq!(replica.checkpoint(), held(3));
    assert!(replica.lacks(&held(2), |_| None).unwrap().is_none());
    replica.apply_replicated(&records[2..], 1).unwrap();
    let missed = replica
        .lacks(&held(2), |_| None)
        .unwrap()
        .expect("a catch-up");
    let missed: Vec<_> = missed.records.iter().map(Result::unwrap).collect();
    assert_eq!(missed, records[2..]);
}

#[test]
fn a_replica_of_another_term_takes_no_segments() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let record = index(&primary, "a", "{}");
    replica.apply_replicated(&[record], 1).unwrap();
    primary.refresh().unwrap();
    let point = primary.commit_point().unwrap();

    assert_eq!(replica.missing_files(&point, 2), None);
    replica.install(&point, 2).unwrap();
    assert_eq!(searched(&replica), 0);
}

/// The names of the files of deletes in `files`.
fn deletes(files: &[String]) -> Vec<&String> {
    files.iter().filter(|name| is_deletes(name)).collect()
}

/// Two copies that write to one segment may name their deletes alike.
#[test]
fn deletes_are_taken_again_from_another_primary_and_after_a_repair() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let mut records = vec![index(&primary, "a", "{}"), index(&primary, "b", "{}")];
    primary.refresh().unwrap();
    records.push(delete(&primary, &records[0]));
    primary.refresh().unwrap();
    replica.apply_replicated(&records, 1).unwrap();
    let first = copy(&primary, &replica);
    let named = deletes(&first);
    assert_eq!(named.len(), 1);

    index(&primary, "c", "{}");
    primary.refresh().unwrap();
    assert_eq!(deletes(&copy(&primary, &replica)).len(), 0);

    let repair = Repair {
        id: "r".to_owned(),
        from: Some(replica.checkpoint()),
        last: true,
        ..Repair::default()
    };
    replica.catch_up(&[], Some(4), 2, Some(repair)).unwrap();
    index(&primary, "d", "{}");
    primary.refresh().unwrap();
    assert_eq!(deletes(&copy_in(&primary, &replica, 2)), named);
    assert_eq!(searched(&replica), 3);
}

/// The files of deletes are taken again under the names this copy's own commit has, and the primary may die meanwhile.
#[test]
fn a_copy_that_breaks_off_leaves_the_last_commit_whole() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let mut records = vec![index(&primary, "a", "{}"), index(&primary, "b", "{}")];
    primary.refresh().unwrap();
    records.push(delete(&primary, &records[0]));
    primary.refresh().unwrap();
    replica.apply_replicated(&records, 1).unwrap();
    copy(&primary, &replica);
    drop(replica);

    // A copy that was just opened does not know whose deletes it has.
    let replica = follower(b.path());
    let record = index(&primary, "c", "{}");
    primary.refresh().unwrap();
    replica.apply_replicated(&[record], 1).unwrap();
    let point = primary.commit_point().unwrap();
    let missing = replica.missing_files(&point, 1).unwrap();
    let named = deletes(&missing);
    assert_eq!(named.len(), 1);
    let mut parts = [
        Ok(Some(b"part".to_vec())),
        Err(io::Error::other("the primary is gone")),
    ]
    .into_iter();
    replica
        .copy_segment_file(named[0], || parts.next().unwrap())
        .unwrap_err();
    drop(replica);

    let promoted = open(b.path());
    promoted.refresh().unwrap();
    assert_eq!(searched(&promoted), 2);
    promoted.commit_point().unwrap();
}

/// Files that arrived whole are not this copy's until it takes the commit they are of.
#[test]
fn files_of_a_commit_that_is_not_installed_change_nothing() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    let replica = follower(b.path());
    let mut records = vec![index(&primary, "a", "{}"), index(&primary, "b", "{}")];
    primary.refresh().unwrap();
    records.push(delete(&primary, &records[0]));
    primary.refresh().unwrap();
    replica.apply_replicated(&records, 1).unwrap();
    copy(&primary, &replica);
    let point = replica.commit_point().unwrap();
    let names: Vec<String> = point.files.iter().map(|(name, _)| name.clone()).collect();
    let [name] = deletes(&names)[..] else {
        panic!("one file of deletes: {names:?}");
    };
    let held = replica.read_segment_file(name, 0, u64::MAX).unwrap();
    let mut other = Some(vec![0; held.len()]);

    replica
        .copy_segment_file(name, || Ok(other.take()))
        .unwrap();

    let read = || replica.read_segment_file(name, 0, u64::MAX).unwrap();
    assert_eq!(read(), held);
    index(&primary, "c", "{}");
    primary.refresh().unwrap();
    copy(&primary, &replica);
    assert_eq!(read(), held, "what an earlier copy left is not taken");
    assert_eq!(searched(&replica), 2);
}
