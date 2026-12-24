use std::{ops::Bound, sync::Arc};

use serde_json::json;

use super::*;
use crate::search::column::{Num, tests::segment};

/// A segment of `docs` documents where document `d` has `n: d % 10`, and every seventh has no `n`.
fn scan(docs: u32, test: Test) -> ColumnScan {
    let values = (0..docs).map(|d| {
        if d % 7 == 0 {
            json!({})
        } else {
            json!({"n": d % 10})
        }
    });
    let segment = segment(values);
    let columns = Columns::open(&segment, "n").unwrap();
    ColumnScan::new(columns, test, None, segment.max_doc(), 1.0)
}

fn expected(docs: u32) -> Vec<DocId> {
    (0..docs).filter(|d| d % 7 != 0 && d % 10 == 3).collect()
}

fn three() -> Test {
    Test::AnyOf(vec![Num::Int(3)])
}

#[test]
fn advancing_finds_every_match_across_blocks() {
    let docs = 3 * BLOCK + 17;
    let mut scan = scan(docs, three());
    let mut found = Vec::new();
    while scan.doc() != TERMINATED {
        found.push(scan.doc());
        scan.advance();
    }
    assert_eq!(found, expected(docs));
}

#[test]
fn seeking_lands_on_the_first_match_at_or_after_the_target() {
    let docs = 3 * BLOCK + 17;
    let all = expected(docs);
    let mut scan = scan(docs, three());
    for target in [
        0,
        5,
        13,
        14,
        BLOCK - 1,
        BLOCK + 3,
        2 * BLOCK + 500,
        2 * BLOCK + 503,
    ] {
        let want = all
            .iter()
            .copied()
            .find(|&d| d >= target)
            .unwrap_or(TERMINATED);
        assert_eq!(scan.seek(target), want, "seek {target}");
        assert_eq!(scan.doc(), want);
    }
    assert_eq!(scan.seek(docs + 5), TERMINATED);
    assert_eq!(scan.advance(), TERMINATED);
}

#[test]
fn a_seek_on_a_match_past_the_block_then_advances_in_order() {
    let docs = 2 * BLOCK;
    let all = expected(docs);
    let mut scan = scan(docs, three());
    let target = all.iter().copied().find(|&d| d > BLOCK + 100).unwrap();
    assert_eq!(scan.seek(target), target);
    let next = all.iter().copied().find(|&d| d > target).unwrap();
    assert_eq!(scan.advance(), next);
}

#[test]
fn tests_without_value_lookups_scan_document_by_document() {
    let docs = BLOCK + 10;
    let mut scan = scan(docs, Test::Exists);
    let mut found = Vec::new();
    while scan.doc() != TERMINATED {
        found.push(scan.doc());
        scan.advance();
    }
    assert_eq!(found, (0..docs).filter(|d| d % 7 != 0).collect::<Vec<_>>());
}

#[test]
fn galloping_counts_the_documents_before_the_target() {
    let docs: Vec<DocId> = (0..100).map(|d| d * 3).collect();
    for target in [0, 1, 3, 4, 50, 297, 298, 1000] {
        assert_eq!(
            gallop(&docs, target),
            docs.partition_point(|&d| d < target),
            "{target}"
        );
    }
    assert_eq!(gallop(&[], 5), 0);
}

/// A segment of `docs` documents where document `d` has `n: d / 100` (so blocks hold narrow ranges), except
/// documents 2000 to 2099, which have none; scanned with or without the column's span bounds.
fn sorted_scan(docs: u32, test: &Test, bounded: bool) -> Vec<DocId> {
    let value = |d: u32| match d {
        2000..2100 => json!({}),
        _ => json!({"n": d / 100}),
    };
    let segment = segment((0..docs).map(value));
    let columns = Columns::open(&segment, "n").unwrap();
    let bounds = bounded
        .then(|| {
            Bounds::of(&columns, test, |column| {
                Arc::new(super::super::spans::measure(column, segment.max_doc()))
            })
        })
        .flatten();
    assert_eq!(bounds.is_some(), bounded);
    let mut scan = ColumnScan::new(columns, test.clone(), bounds, segment.max_doc(), 1.0);
    let mut found = Vec::new();
    // Advance, and now and then seek ahead, as a conjunction would.
    while scan.doc() != TERMINATED {
        found.push(scan.doc());
        if scan.doc().is_multiple_of(97) {
            scan.seek(scan.doc() + 300);
        } else {
            scan.advance();
        }
    }
    found
}

#[test]
fn span_bounds_skip_and_take_blocks_without_changing_matches() {
    let docs = 6 * BLOCK + 5;
    for test in [
        Test::Between(Bound::Included(Num::Int(40)), Bound::Excluded(Num::Int(43))),
        Test::Between(Bound::Included(Num::Int(19)), Bound::Included(Num::Int(21))),
        Test::Between(Bound::Unbounded, Bound::Included(Num::Int(3))),
        Test::Between(Bound::Included(Num::Int(500)), Bound::Unbounded),
        Test::AnyOf(vec![Num::Int(7), Num::Int(150), Num::Int(240)]),
    ] {
        let plain = sorted_scan(docs, &test, false);
        assert!(
            !plain.is_empty() || matches!(test, Test::Between(Bound::Included(Num::Int(500)), _))
        );
        assert_eq!(sorted_scan(docs, &test, true), plain, "{test:?}");
    }
}
