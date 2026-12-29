use std::{cell::Cell, io};

use edgewit_core::wal::{Op, Record};
use rstest::rstest;

use super::{parts, record_bytes};

fn record(seq_no: u64, source_len: usize) -> Record {
    Record {
        seq_no,
        op: Op::Index,
        id: format!("{seq_no}"),
        version: 1,
        source: Some("x".repeat(source_len)),
        routing: None,
    }
}

/// The `_seq_no`s of each part of at most `limit` bytes.
fn seq_nos(records: Vec<Record>, limit: usize) -> Vec<Vec<u64>> {
    parts(records.into_iter().map(Ok), limit)
        .map(|part| part.unwrap().iter().map(|record| record.seq_no).collect())
        .collect()
}

#[test]
fn no_records_are_one_empty_part() {
    assert_eq!(seq_nos(Vec::new(), 100), vec![Vec::<u64>::new()]);
}

#[rstest]
#[case::all_fit(1000, vec![vec![0, 1, 2, 3]])]
#[case::two_per_part(2 * (100 + 1 + 64), vec![vec![0, 1], vec![2, 3]])]
#[case::one_per_part(100 + 1 + 64, vec![vec![0], vec![1], vec![2], vec![3]])]
#[case::a_record_larger_than_the_limit_is_a_part_alone(10, vec![vec![0], vec![1], vec![2], vec![3]])]
fn records_are_cut_into_parts_in_order(#[case] limit: usize, #[case] expected: Vec<Vec<u64>>) {
    let records: Vec<Record> = (0..4).map(|seq_no| record(seq_no, 100)).collect();
    assert_eq!(record_bytes(&records[0]), 100 + 1 + 64);
    assert_eq!(seq_nos(records, limit), expected);
}

/// A shard is never in memory whole: a part and the record after it are all that was read.
#[test]
fn a_part_is_read_when_it_is_asked_for() {
    let read = Cell::new(0);
    let records = (0..100).map(|seq_no| {
        read.set(read.get() + 1);
        Ok(record(seq_no, 100))
    });
    let mut parts = parts(records, 2 * (100 + 1 + 64));
    assert_eq!(read.get(), 0);
    assert_eq!(parts.next().unwrap().unwrap().len(), 2);
    assert_eq!(read.get(), 3);
}

#[test]
fn a_record_that_cannot_be_read_ends_the_copy() {
    let records = vec![Ok(record(0, 100)), Err(io::Error::other("damaged"))];
    let err = parts(records.into_iter(), 1000)
        .collect::<io::Result<Vec<_>>>()
        .unwrap_err();
    assert_eq!(err.to_string(), "damaged");
}
