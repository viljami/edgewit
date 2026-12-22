use super::{History, MAX_DELETES};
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
    history.set_term(7);
    history.save().unwrap();

    let loaded = History::load(dir.path(), 9).unwrap();
    assert_eq!(loaded.term(), 7);
    assert_eq!(loaded.deletes_since(0).unwrap().len(), 1);

    std::fs::write(dir.path().join(super::FILE), b"not json").unwrap();
    let fresh = History::load(dir.path(), 9).unwrap();
    assert_eq!(fresh.term(), 0);
    assert!(fresh.deletes_since(8).is_none());
    assert!(fresh.deletes_since(9).unwrap().is_empty());
}
