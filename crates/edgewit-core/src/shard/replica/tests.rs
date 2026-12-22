use std::path::Path;

use super::super::{Change, Shard};
use crate::wal::{Op, Record};

const MEMORY: usize = 15 << 20;

fn open(dir: &Path) -> Shard {
    Shard::open(dir, MEMORY, &crate::mapping::Mappings::default()).unwrap()
}

fn index(shard: &Shard, id: &str, source: &str) {
    let source = source.to_owned();
    shard.write(id, |_| Ok(Change::Index(source))).unwrap();
}

fn delete(shard: &Shard, id: &str) {
    shard.write(id, |_| Ok(Change::Delete)).unwrap();
}

/// Every document of `shard` as `(id, source)`, sorted by id.
fn docs(shard: &Shard) -> Vec<(String, String)> {
    let (records, _) = shard.snapshot().unwrap();
    let mut docs: Vec<(String, String)> = records
        .into_iter()
        .map(|record| (record.id, record.source.unwrap_or_default()))
        .collect();
    docs.sort();
    docs
}

/// A replica holding `primary` as it is now, copied whole under `term`.
fn copy_of(primary: &Shard, dir: &Path, term: u64) -> Shard {
    let replica = open(dir);
    let (records, next) = primary.snapshot().unwrap();
    replica.restore(&records, next, term).unwrap();
    replica
}

#[test]
fn a_replica_caught_up_from_its_checkpoint_holds_what_the_primary_holds() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    index(&primary, "kept", r#"{"n":1}"#);
    index(&primary, "changed", r#"{"n":2}"#);
    index(&primary, "gone", r#"{"n":3}"#);
    let replica = copy_of(&primary, b.path(), 1);
    assert_eq!(replica.checkpoint(), (1, 3));

    index(&primary, "changed", r#"{"n":20}"#);
    delete(&primary, "gone");
    index(&primary, "new", r#"{"n":4}"#);
    let (records, next) = primary.changes_since(3).unwrap().unwrap();
    let ops: Vec<(u64, Op, &str)> = records
        .iter()
        .map(|record| (record.seq_no, record.op, record.id.as_str()))
        .collect();
    assert_eq!(
        ops,
        vec![
            (3, Op::Index, "changed"),
            (4, Op::Delete, "gone"),
            (5, Op::Index, "new")
        ]
    );
    replica.catch_up(&records, Some(next)).unwrap();

    assert_eq!(docs(&replica), docs(&primary));
    assert_eq!(replica.checkpoint(), (1, 6));
}

#[test]
fn deletes_survive_a_restart_and_still_catch_a_replica_up() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    index(&primary, "x", "{}");
    let replica = copy_of(&primary, b.path(), 2);
    delete(&primary, "x");
    primary.refresh().unwrap();
    drop(primary);
    let primary = open(a.path());

    let (records, next) = primary.changes_since(1).unwrap().unwrap();
    replica.catch_up(&records, Some(next)).unwrap();
    assert!(docs(&replica).is_empty());
}

#[test]
fn a_checkpoint_survives_a_restart_with_its_term() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    index(&primary, "x", "{}");
    let replica = copy_of(&primary, b.path(), 3);
    let record = Record {
        seq_no: 1,
        op: Op::Index,
        id: "y".to_owned(),
        version: 1,
        source: Some("{}".to_owned()),
        routing: None,
    };
    replica.apply_replicated(&[record], 3).unwrap();
    replica.refresh().unwrap();
    drop(replica);

    assert_eq!(open(b.path()).checkpoint(), (3, 2));
}

#[test]
fn replicated_records_that_leave_a_gap_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let replica = open(dir.path());
    let at = |seq_no: u64| Record {
        seq_no,
        op: Op::Index,
        id: format!("d{seq_no}"),
        version: 1,
        source: Some("{}".to_owned()),
        routing: None,
    };
    assert_eq!(replica.apply_replicated(&[at(0), at(1)], 1).unwrap(), 2);
    assert!(replica.apply_replicated(&[at(3)], 1).is_err());
    assert_eq!(replica.checkpoint(), (1, 2));
    assert_eq!(replica.apply_replicated(&[at(1), at(2)], 1).unwrap(), 3);
}

#[test]
fn a_replica_further_behind_than_the_kept_deletes_gets_no_changes() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let primary = open(a.path());
    index(&primary, "x", "{}");
    let replica = copy_of(&primary, b.path(), 1);
    // A copy restored whole keeps deletes only from its own next `_seq_no` on.
    assert!(replica.changes_since(0).unwrap().is_none());
    assert!(replica.changes_since(1).unwrap().is_some());
    assert!(replica.changes_since(2).unwrap().is_none());
}

#[test]
fn records_of_another_primary_term_wait_for_a_recovery() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let old = open(a.path());
    index(&old, "acknowledged", "{}");
    let replica = copy_of(&old, b.path(), 1);
    // The new primary of term 2 reuses `_seq_no` 1, which the old primary's last write took on this copy only.
    let at = |seq_no: u64, id: &str| Record {
        seq_no,
        op: Op::Index,
        id: id.to_owned(),
        version: 1,
        source: Some("{}".to_owned()),
        routing: None,
    };
    replica.apply_replicated(&[at(1, "lost")], 1).unwrap();

    assert!(replica.apply_replicated(&[at(1, "new")], 2).is_err());
    assert!(replica.apply_replicated(&[at(2, "later")], 2).is_err());
    assert!(replica.apply_replicated(&[at(1, "late")], 0).is_err());
    assert_eq!(replica.checkpoint(), (1, 2));
}
