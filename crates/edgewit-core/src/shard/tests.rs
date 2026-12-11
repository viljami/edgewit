use std::path::Path;

use super::*;
use crate::error::ErrorKind;

const MEMORY: usize = 15 << 20;

fn open(dir: &Path) -> Shard {
    Shard::open(dir, MEMORY).unwrap()
}

fn index(shard: &Shard, id: &str, source: &str) -> Written {
    let source = source.to_owned();
    shard.write(id, |_| Ok(Change::Index(source))).unwrap()
}

fn delete(shard: &Shard, id: &str) -> Written {
    shard.write(id, |_| Ok(Change::Delete)).unwrap()
}

fn written(outcome: Outcome, version: u64, seq_no: u64) -> Written {
    Written {
        outcome,
        version,
        seq_no,
    }
}

fn source(shard: &Shard, id: &str) -> Option<String> {
    shard.get(id).unwrap().map(|doc| doc.source)
}

#[test]
fn versions_count_per_document_and_seq_nos_per_index() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    assert_eq!(index(&shard, "1", "{}"), written(Outcome::Created, 1, 0));
    assert_eq!(index(&shard, "1", "{}"), written(Outcome::Updated, 2, 1));
    assert_eq!(index(&shard, "2", "{}"), written(Outcome::Created, 1, 2));
    assert_eq!(delete(&shard, "1"), written(Outcome::Deleted, 3, 3));
    assert_eq!(delete(&shard, "1"), written(Outcome::NotFound, 4, 4));
    assert_eq!(delete(&shard, "3"), written(Outcome::NotFound, 1, 5));
    assert_eq!(index(&shard, "1", "{}"), written(Outcome::Created, 5, 6));
    assert_eq!(index(&shard, "3", "{}"), written(Outcome::Created, 2, 7));
}

#[test]
fn get_is_real_time_before_and_after_a_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", r#"{"x":1}"#);
    assert_eq!(source(&shard, "a").as_deref(), Some(r#"{"x":1}"#));
    shard.refresh().unwrap();
    assert_eq!(
        shard.get("a").unwrap(),
        Some(StoredDoc {
            source: r#"{"x":1}"#.to_owned(),
            version: 1,
            seq_no: 0
        })
    );
    delete(&shard, "a");
    assert_eq!(source(&shard, "a"), None);
    shard.refresh().unwrap();
    assert_eq!(source(&shard, "a"), None);
    assert_eq!(index(&shard, "a", "{}"), written(Outcome::Created, 3, 2));
}

#[test]
fn a_refused_change_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    let error = shard
        .write("a", |current| {
            Err(IndexError::document_exists(
                "a",
                current.unwrap().version,
                "i",
                "u",
            ))
        })
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::VersionConflictEngineException);
    assert_eq!(index(&shard, "b", "{}"), written(Outcome::Created, 1, 1));
}

#[test]
fn a_noop_keeps_version_and_seq_no() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    index(&shard, "b", "{}");
    let noop = shard.write("a", |_| Ok(Change::Noop)).unwrap();
    assert_eq!(noop, written(Outcome::Noop, 1, 0));
    assert_eq!(index(&shard, "c", "{}"), written(Outcome::Created, 1, 2));
}

#[test]
fn acknowledged_writes_survive_a_crash_without_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", r#"{"v":1}"#);
    shard.refresh().unwrap();
    index(&shard, "a", r#"{"v":2}"#);
    index(&shard, "b", r#"{"v":3}"#);
    delete(&shard, "b");
    // Dropping without a commit is what kill -9 leaves: tantivy has only the first write, the WAL the rest.
    drop(shard);

    let shard = open(dir.path());
    assert_eq!(
        shard.get("a").unwrap(),
        Some(StoredDoc {
            source: r#"{"v":2}"#.to_owned(),
            version: 2,
            seq_no: 1
        })
    );
    assert_eq!(source(&shard, "b"), None);
    assert_eq!(index(&shard, "c", "{}"), written(Outcome::Created, 1, 4));
}

#[test]
fn recovery_commits_so_the_next_start_replays_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    drop(shard);
    drop(open(dir.path()));

    let (_, records) = Wal::open(&dir.path().join("wal")).unwrap();
    assert!(records.is_empty());
    let shard = open(dir.path());
    assert_eq!(index(&shard, "a", "{}"), written(Outcome::Updated, 2, 1));
}

#[test]
fn refresh_if_due_waits_for_the_interval() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    shard.refresh_if_due(None).unwrap();
    shard.refresh_if_due(Some(Duration::from_hours(1))).unwrap();
    assert!(!shard.lock().live.is_empty(), "not due yet");
    shard.refresh_if_due(Some(Duration::ZERO)).unwrap();
    assert!(shard.lock().live.is_empty(), "committed");
    assert_eq!(source(&shard, "a").as_deref(), Some("{}"));
}

#[test]
fn the_writer_lives_only_until_the_next_commit() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    assert!(!shard.lock().store.has_writer(), "no writer after open");
    index(&shard, "a", "{}");
    assert!(shard.lock().store.has_writer());
    shard.refresh().unwrap();
    assert!(!shard.lock().store.has_writer(), "closed by the commit");
    assert_eq!(source(&shard, "a").as_deref(), Some("{}"));
}
