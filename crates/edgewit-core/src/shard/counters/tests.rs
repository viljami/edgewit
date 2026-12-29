//! What each write, read and search of a shard adds to its counters.

use std::path::Path;

use rstest::rstest;

use super::*;
use crate::{
    mapping::Mappings,
    shard::{Change, Shard, Write},
};

fn open(dir: &Path) -> Shard {
    Shard::open(dir, 15 << 20, &Mappings::default()).unwrap()
}

fn index(shard: &Shard, id: &str) {
    shard
        .write(id, |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();
}

#[test]
fn writes_are_counted_by_what_came_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    for id in ["1", "1", "2"] {
        index(&shard, id);
    }
    for id in ["1", "never"] {
        shard.write(id, |_| Ok(Change::Delete)).unwrap();
    }
    shard.write("2", |_| Ok(Change::Noop)).unwrap();
    for kind in [
        ErrorKind::VersionConflictEngineException,
        ErrorKind::VersionConflictEngineException,
        ErrorKind::IllegalArgumentException,
    ] {
        let refused = shard.write("2", move |_| Err(IndexError::of(kind, "no")));
        assert_eq!(refused.unwrap_err().kind, kind);
    }

    let now = shard.counters.snapshot();
    assert_eq!((now.indexed.total, now.deleted.total), (3, 2));
    assert_eq!((now.noop_updates, now.index_failed), (1, 2));
    assert!(now.last_indexed > 0);
    assert_eq!(now.found.total + now.missing.total, 0);
}

/// An update reads the document first.
#[test]
fn the_reads_of_updates_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "1");
    for id in ["1", "2"] {
        let write = Write::new(id.to_owned(), Box::new(|_| Ok(Change::Noop)));
        shard.write_one(write.updating()).unwrap();
    }

    let now = shard.counters.snapshot();
    assert_eq!((now.found.total, now.missing.total), (1, 1));
    assert_eq!(now.noop_updates, 2);
}

#[test]
fn the_log_holds_what_no_commit_covers() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    let empty = shard.counters.snapshot();
    assert_eq!((empty.wal.ops, empty.wal.next_seq_no), (0, 0));
    assert_eq!((empty.refreshes.total, empty.commits.total), (0, 0));
    index(&shard, "1");
    index(&shard, "2");
    let written = shard.counters.snapshot();
    assert_eq!((written.wal.ops, written.wal.next_seq_no), (2, 2));
    assert!(written.wal.bytes > empty.wal.bytes);
    assert_eq!((written.refreshes.total, written.commits.total), (0, 0));

    shard.refresh().unwrap();
    let refreshed = shard.counters.snapshot();
    assert_eq!((refreshed.wal.ops, refreshed.wal.next_seq_no), (0, 2));
    assert_eq!((refreshed.refreshes.total, refreshed.commits.total), (1, 1));

    index(&shard, "3");
    drop(shard);
    let opened = open(dir.path()).counters.snapshot();
    // Opening commits what it finds in the log.
    assert_eq!((opened.wal.ops, opened.wal.next_seq_no), (0, 3));
    assert_eq!(opened.indexed.total, 0);
}

#[test]
fn a_count_is_a_query_and_a_fetch() {
    let counters = Counters::default();
    assert_eq!(counters.pass(|| Ok::<_, ()>(3)), Ok(3));
    assert_eq!(counters.pass(|| Err::<(), _>("no")), Err("no"));

    let now = counters.snapshot();
    assert_eq!((now.queries.total, now.fetches.total), (1, 1));
    assert_eq!((now.queries_failed, now.queries.current), (1, 0));
}

#[rstest]
#[case::all(4, 4, 80)]
#[case::one_of_four(1, 4, 20)]
#[case::none(0, 4, 0)]
#[case::none_at_all(0, 0, 0)]
fn a_shard_has_its_part_of_the_time(#[case] hits: usize, #[case] all: usize, #[case] millis: u64) {
    let counters = Counters::default();
    let groups = ["shop".to_owned()];
    counters.fetch(&groups, hits, all, Duration::from_millis(80));
    let fetches = counters.snapshot().fetches;
    let shop = counters.groups.named("shop")["shop"];
    assert_eq!((shop.fetch_total, shop.query_total), (1, 0));
    assert_eq!(shop.fetch_time, Duration::from_millis(millis));
    assert_eq!((fetches.total, fetches.millis), (1, millis));
}

#[test]
fn documents_that_are_read_are_there_or_not() {
    let counters = Counters::default();
    for is_there in [true, true, false] {
        counters.got(is_there, Duration::from_millis(5));
    }
    let now = counters.snapshot();
    assert_eq!((now.found.total, now.found.millis), (2, 10));
    assert_eq!((now.missing.total, now.missing.millis), (1, 5));
}
