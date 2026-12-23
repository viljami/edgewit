use tempfile::TempDir;

use super::*;
use crate::{snapshot::store::FsStore, wal::Op};

fn record(seq_no: u64) -> Record {
    Record {
        seq_no,
        op: Op::Index,
        id: seq_no.to_string(),
        version: 1,
        source: Some("{\"text\": \"two\\nlines\"}".to_owned()),
        routing: None,
    }
}

fn commit(term: u64, seq_no: u64) -> Manifest {
    Manifest {
        term,
        seq_no,
        meta: String::new(),
        files: Vec::new(),
        dropped: Vec::new(),
    }
}

fn log(dir: &TempDir) -> Log {
    Log::new(Arc::new(FsStore::new(dir.path())), "uuid", 3)
}

fn seq_nos(log: &Log, commit: &Manifest) -> Vec<u64> {
    let (records, _) = log.since(commit).unwrap();
    records.iter().map(|record| record.seq_no).collect()
}

#[test]
fn the_records_after_a_commit_come_back_in_order() {
    let dir = TempDir::new().unwrap();
    let log = log(&dir);
    assert_eq!(log.append(1, &[]).unwrap(), 0);
    // Writers may upload in another order than they wrote.
    for batch in [&[10][..], &[2, 0, 1], &[9, 3]] {
        let records: Vec<Record> = batch.iter().copied().map(record).collect();
        assert!(log.append(1, &records).unwrap() > 0);
    }
    assert_eq!(log.since(&commit(1, 9)).unwrap().0, [record(9), record(10)]);
    assert_eq!(seq_nos(&log, &commit(1, 0)), [0, 1, 2, 3, 9, 10]);
    assert!(seq_nos(&log, &commit(1, 11)).is_empty());
}

#[test]
fn a_reader_ignores_the_log_of_a_primary_that_was_replaced() {
    let dir = TempDir::new().unwrap();
    let log = log(&dir);
    log.append(1, &[record(4), record(5)]).unwrap();
    log.append(12, &[record(4)]).unwrap();
    assert_eq!(seq_nos(&log, &commit(12, 4)), [4]);
}

#[test]
fn what_a_commit_holds_is_removed() {
    let dir = TempDir::new().unwrap();
    let log = log(&dir);
    for (term, seq_no) in [(1, 9), (2, 3), (2, 4), (2, 5), (3, 4)] {
        log.append(term, &[record(seq_no)]).unwrap();
    }
    log.trim(&commit(2, 5)).unwrap();
    let left = log.store.list("uuid").unwrap();
    let left: Vec<&str> = left.iter().map(|object| object.key.as_str()).collect();
    assert_eq!(left, ["uuid/3/translog/2/5-5", "uuid/3/translog/3/4-4"]);
}

#[test]
fn a_damaged_object_is_an_error() {
    let dir = TempDir::new().unwrap();
    let log = log(&dir);
    log.append(1, &[record(1)]).unwrap();
    std::fs::write(dir.path().join("uuid/3/translog/1/1-1"), "{\"seq").unwrap();
    assert!(
        log.since(&commit(1, 0))
            .unwrap_err()
            .to_string()
            .contains("damaged")
    );
}

#[test]
fn a_term_ends_when_a_later_one_begins() {
    let dir = TempDir::new().unwrap();
    let log = log(&dir);
    log.append(1, &[record(0)]).unwrap();
    log.fence(2).unwrap();
    let refused = log.append(1, &[record(1)]).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "primary term [1] is over: the log holds records of [2]"
    );
    assert!(log.fence(1).is_err());
    log.fence(2).unwrap();
    log.append(2, &[record(1)]).unwrap();
    assert_eq!(seq_nos(&log, &commit(2, 0)), [1]);
}
