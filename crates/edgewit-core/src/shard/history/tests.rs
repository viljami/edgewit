use super::{History, MAX_DELETES, MAX_STARTS, Start};
use crate::wal::{Op, Record};

fn record(seq_no: u64, op: Op) -> Record {
    Record {
        seq_no,
        op,
        id: format!("d{seq_no}"),
        version: 1,
        source: (op == Op::Index).then(|| "{}".to_owned()),
        routing: None,
    }
}

#[test]
fn only_new_deletes_from_its_start_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::load(dir.path(), 5).unwrap();
    for (seq_no, op) in [
        (3, Op::Delete),
        (5, Op::Index),
        (6, Op::Delete),
        (6, Op::Delete),
        (8, Op::Delete),
    ] {
        history.record(&record(seq_no, op));
    }
    let kept: Vec<u64> = history
        .deletes_since(5)
        .unwrap()
        .iter()
        .map(|record| record.seq_no)
        .collect();
    assert_eq!(kept, vec![6, 8]);
    assert_eq!(history.deletes_since(7).unwrap().len(), 1);
    assert!(history.deletes_since(4).is_none());
}

#[test]
fn the_oldest_deletes_beyond_the_limit_are_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::load(dir.path(), 0).unwrap();
    let total = u64::try_from(MAX_DELETES).unwrap() + 2;
    for seq_no in 0..total {
        history.record(&record(seq_no, Op::Delete));
    }
    assert!(history.deletes_since(1).is_none());
    assert_eq!(history.deletes_since(2).unwrap().len(), MAX_DELETES);
}

#[test]
fn a_saved_history_loads_back_and_an_unreadable_one_starts_over() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::load(dir.path(), 0).unwrap();
    history.record(&record(2, Op::Delete));
    history.take_over(7, 3).unwrap();

    let loaded = History::load(dir.path(), 9).unwrap();
    assert_eq!(loaded.term(), 7);
    assert_eq!(loaded.starts(), [Start { term: 7, seq_no: 3 }]);
    assert_eq!(loaded.deletes_since(0).unwrap().len(), 1);

    std::fs::write(dir.path().join(super::FILE), b"not json").unwrap();
    let fresh = History::load(dir.path(), 9).unwrap();
    assert_eq!(fresh.term(), 0);
    assert!(fresh.deletes_since(8).is_none());
    assert!(fresh.deletes_since(9).unwrap().is_empty());
}

#[test]
fn copies_agree_up_to_where_the_next_term_started() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::load(dir.path(), 0).unwrap();
    history.begin(1).unwrap();
    history.take_over(3, 10).unwrap();
    history.take_over(4, 20).unwrap();
    // The same term again changes nothing.
    history.take_over(4, 25).unwrap();

    let own = 30;
    assert_eq!(history.shared(1, 8, own), Some(8));
    assert_eq!(history.shared(1, 12, own), Some(10));
    assert_eq!(history.shared(3, 25, own), Some(20));
    assert_eq!(history.shared(4, 25, own), Some(25));
    assert_eq!(history.shared(4, 31, own), Some(30));
    assert_eq!(history.shared(2, 5, own), None);
    assert_eq!(history.shared(0, 0, own), None);
}

#[test]
fn the_oldest_terms_beyond_the_limit_are_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::load(dir.path(), 0).unwrap();
    let last = u64::try_from(MAX_STARTS).unwrap() + 1;
    for term in 1..=last {
        history.take_over(term, term).unwrap();
    }
    assert_eq!(history.shared(1, 1, last), None);
    assert_eq!(history.shared(2, 2, last), Some(2));
    assert_eq!(history.starts().len(), MAX_STARTS);
}

/// A file as a release before ADR 0128 wrote it: its term may not be that of the last documents.
#[test]
fn a_history_without_starts_agrees_with_no_older_term() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(super::FILE),
        br#"{"from":0,"term":1,"deletes":[]}"#,
    )
    .unwrap();
    let mut history = History::load(dir.path(), 5).unwrap();
    assert_eq!((history.term(), history.starts()), (1, [].as_slice()));

    history.take_over(2, 5).unwrap();
    assert_eq!(history.shared(1, 3, 5), None);
}

#[test]
fn deletes_that_came_in_segments_are_known_once_their_records_arrive() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::load(dir.path(), 0).unwrap();
    history.record(&record(1, Op::Delete));
    history.awaits(3, 5);
    assert!(history.deletes_since(0).is_none());
    history.save().unwrap();
    // On disk they are not known: a crash loses the wait.
    let loaded = History::load(dir.path(), 9).unwrap();
    assert!(loaded.deletes_since(4).is_none());
    assert!(loaded.deletes_since(5).unwrap().is_empty());

    history.arrived(&record(3, Op::Delete));
    assert!(history.deletes_since(4).is_none());
    // A record that arrives a second time changes nothing.
    history.arrived(&record(3, Op::Delete));
    history.arrived(&record(4, Op::Index));
    assert_eq!(history.deletes_since(0).unwrap().len(), 2);
}

/// A replica that copies segments was caught up past the records it still waited for, and they arrive afterwards.
#[test]
fn a_delete_that_arrives_after_a_later_one_is_kept_in_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = History::load(dir.path(), 10).unwrap();
    history.awaits(10, 16);
    history.record(&record(17, Op::Delete));
    for seq_no in 10..16 {
        let op = if seq_no == 12 { Op::Delete } else { Op::Index };
        history.arrived(&record(seq_no, op));
    }

    let kept: Vec<u64> = history
        .deletes_since(11)
        .unwrap()
        .iter()
        .map(|record| record.seq_no)
        .collect();
    assert_eq!(kept, [12, 17]);
}
