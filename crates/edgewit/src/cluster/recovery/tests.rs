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

/// The `_seq_no`s of each part.
fn seq_nos(parts: &[&[Record]]) -> Vec<Vec<u64>> {
    parts
        .iter()
        .map(|part| part.iter().map(|record| record.seq_no).collect())
        .collect()
}

#[test]
fn no_records_are_one_empty_part() {
    assert_eq!(seq_nos(&parts(&[], 100)), vec![Vec::<u64>::new()]);
}

#[rstest]
#[case::all_fit(1000, vec![vec![0, 1, 2, 3]])]
#[case::two_per_part(2 * (100 + 1 + 64), vec![vec![0, 1], vec![2, 3]])]
#[case::one_per_part(100 + 1 + 64, vec![vec![0], vec![1], vec![2], vec![3]])]
#[case::a_record_larger_than_the_limit_is_a_part_alone(10, vec![vec![0], vec![1], vec![2], vec![3]])]
fn records_are_cut_into_parts_in_order(#[case] limit: usize, #[case] expected: Vec<Vec<u64>>) {
    let records: Vec<Record> = (0..4).map(|seq_no| record(seq_no, 100)).collect();
    assert_eq!(record_bytes(&records[0]), 100 + 1 + 64);
    assert_eq!(seq_nos(&parts(&records, limit)), expected);
}
