//! Taking back a copy that holds writes its new primary never got.

use rstest::rstest;

use super::{Copy, is_other_repair, lacks, operations, parts, read, record, shard_with};
use crate::{shard::history::MAX_DELETES, wal::Op};

/// Three copies of `a`, `b` and `c`. The old primary changes the documents `lost` names, deleting those without a
/// source, and only `other` gets that; `new` takes over in term 2. Returns `(old, new, other)`.
fn parted(lost: &[(&str, Option<&str>)]) -> (Copy, Copy, Copy) {
    let (old, mut replicas) = shard_with(2);
    let (new, other) = (replicas.remove(0), replicas.remove(0));
    for (id, source) in lost {
        let records = old.write(id, *source);
        other.shard.apply_replicated(&records, 1).unwrap();
    }
    new.lead(2);
    (old, new, other)
}

/// The old primary's last write reached one replica, and the other one takes over.
#[rstest]
#[case::before_the_new_primary_wrote(0)]
#[case::the_new_primary_reused_its_seq_no(1)]
#[case::the_new_primary_wrote_more(3)]
fn a_write_the_new_primary_never_got_is_taken_back(#[case] writes: u64) {
    let (old, new, other) = parted(&[("lost", Some("{}"))]);
    for n in 0..writes {
        new.write(&format!("new{n}"), Some("{}"));
    }

    for copy in [old, other] {
        // It does not take the new primary's writes meanwhile.
        for seq_no in [3, 4] {
            let new = record(seq_no, "new");
            let refused = copy.shard.apply_replicated(&[new], 2).unwrap_err();
            let refused = refused.to_string();
            assert!(
                refused.ends_with(", not 2: it must be recovered first"),
                "{refused}"
            );
        }
        let (source, held) = lacks(&new, &copy).unwrap();
        assert_eq!((source.back, held.next_seq_no), (Some(3), 4));
        assert_eq!(
            operations(&read(&source.records))[0],
            (0, Op::Delete, "lost")
        );
        assert_eq!(source.records.len() as u64, 1 + writes);

        copy.take_all(&source, Some(&held), "r");
        assert_eq!(copy.docs(), new.docs());
        assert_eq!(copy.shard.checkpoint(), new.shard.checkpoint());
        // It takes the writes that follow, at the `_seq_no`s it held others at.
        let next = record(3 + writes, "next");
        copy.shard.apply_replicated(&[next], 2).unwrap();
        assert!(copy.shard.get("next").unwrap().is_some());
    }
}

#[test]
fn the_documents_it_changed_come_back_as_the_primary_holds_them() {
    let lost = [
        ("a", Some(r#"{"lost":1}"#)),
        ("b", None),
        ("c", Some(r#"{"lost":1}"#)),
        ("d", Some("{}")),
        ("d", None),
        ("e", Some("{}")),
    ];
    let (_, new, other) = parted(&lost);
    new.write("c", Some(r#"{"n":2}"#));
    new.write("e", Some(r#"{"n":2}"#));

    let (source, held) = lacks(&new, &other).unwrap();
    // `c` and `e` come with the primary's own writes, the others as they were before the copies parted.
    assert_eq!(
        operations(&read(&source.records)),
        [
            (0, Op::Index, "a"),
            (0, Op::Delete, "d"),
            (1, Op::Index, "b"),
            (3, Op::Index, "c"),
            (4, Op::Index, "e"),
        ]
    );
    other.take_all(&source, Some(&held), "r");

    assert_eq!(other.docs(), new.docs());
    let other = other.restarted();
    assert_eq!(other.docs(), new.docs());
}

/// With segment replication, a copy holds the records it got since its primary's last segments without indexing them.
#[test]
fn a_copy_that_only_holds_the_records_of_its_lost_writes_loses_them_too() {
    let (old, mut replicas) = shard_with(2);
    let (new, other) = (replicas.remove(0), replicas.remove(0));
    other.shard.refresh().unwrap();
    other.shard.follow(true).unwrap();
    for (id, source) in [
        ("lost", Some("{}")),
        ("a", Some(r#"{"lost":1}"#)),
        ("b", None),
    ] {
        let records = old.write(id, source);
        other.shard.apply_replicated(&records, 1).unwrap();
    }
    new.lead(2);

    let (source, held) = lacks(&new, &other).unwrap();
    assert_eq!(
        operations(&read(&source.records)),
        [
            (0, Op::Index, "a"),
            (0, Op::Delete, "lost"),
            (1, Op::Index, "b")
        ]
    );
    other.take_all(&source, Some(&held), "r");
    assert_eq!(other.docs(), new.docs());
    assert_eq!(other.shard.get("lost").unwrap(), None);
}

/// Undoing a write is not an operation of the shard, so its change feed does not show one.
#[test]
fn undoing_a_write_leaves_no_delete_in_the_history() {
    let (_, new, other) = parted(&[("lost", Some("{}"))]);
    let (source, held) = lacks(&new, &other).unwrap();
    other.take_all(&source, Some(&held), "r");
    let deletes = other.shard.lock().history.deletes_since(1);
    assert_eq!(deletes, Some(Vec::new()));
    assert_eq!(other.shard.lock().history.deletes_since(0), None);
}

/// The deletes a copy lost must not reach the copies it repairs later.
#[test]
fn a_copy_that_was_taken_back_repairs_others_in_turn() {
    let (old, new, other) = parted(&[("b", None), ("lost", Some("{}"))]);
    let (source, held) = lacks(&new, &other).unwrap();
    other.take_all(&source, Some(&held), "r");
    let records = new.write("a", None);
    other.shard.apply_replicated(&records, 2).unwrap();

    other.lead(3);
    let (source, held) = lacks(&other, &new).unwrap();
    assert_eq!(operations(&read(&source.records)), []);
    new.take_all(&source, Some(&held), "s");
    let (source, held) = lacks(&other, &old).unwrap();
    assert_eq!(
        operations(&read(&source.records)),
        [
            (0, Op::Delete, "lost"),
            (1, Op::Index, "b"),
            (3, Op::Delete, "a")
        ]
    );
    old.take_all(&source, Some(&held), "t");
    for copy in [new, old] {
        assert_eq!(copy.docs(), other.docs());
    }
}

#[test]
fn a_take_back_that_is_interrupted_leaves_a_copy_of_no_term() {
    let lost = ["l0", "l1", "l2", "l3", "l4"].map(|id| (id, Some("{}")));
    let (_, new, other) = parted(&lost);
    let (source, held) = lacks(&new, &other).unwrap();
    assert_eq!(parts(&source), 3);
    for at in 0..2 {
        other.take(&source, Some(&held), at, "r").unwrap();
    }
    let other = other.restarted();
    assert_eq!(other.shard.checkpoint().term, 0);
    assert!(lacks(&new, &other).is_none());
    is_other_repair(&other.take(&source, Some(&held), 2, "r"));
}

/// The old primary got one more write after it said what it holds.
#[test]
fn a_copy_that_wrote_more_since_it_was_asked_is_not_taken_back() {
    let (_, new, other) = parted(&[("lost", Some("{}"))]);
    let (source, held) = lacks(&new, &other).unwrap();
    other
        .shard
        .apply_replicated(&[record(4, "late")], 1)
        .unwrap();
    is_other_repair(&other.take(&source, Some(&held), 0, "r"));
    assert_eq!(other.shard.checkpoint().term, 1);
}

#[test]
fn a_copy_that_cannot_tell_what_it_wrote_is_copied_whole() {
    let (_, new, other) = parted(&[("lost", Some("{}"))]);
    let held = other.shard.checkpoint();
    assert!(new.shard.lacks(&held, |_| None).unwrap().is_none());

    // So many writes are as cheap to copy whole.
    let many: Vec<_> = (4..)
        .take(MAX_DELETES)
        .map(|seq_no| record(seq_no, &format!("d{seq_no}")))
        .collect();
    other
        .shard
        .apply_replicated(&many[..MAX_DELETES - 1], 1)
        .unwrap();
    assert_eq!(
        other.shard.written_since(3).unwrap().map(|ids| ids.len()),
        Some(MAX_DELETES)
    );
    other
        .shard
        .apply_replicated(&many[MAX_DELETES - 1..], 1)
        .unwrap();
    assert_eq!(other.shard.written_since(3).unwrap(), None);
    assert!(lacks(&new, &other).is_none());
}

/// The new primary took over before it got any write.
#[test]
fn copies_with_nothing_in_common_start_over() {
    let (old, new) = (Copy::new(), Copy::new());
    old.lead(1);
    let first = old.write("a", Some("{}"));
    new.lead(2);
    new.write("b", Some("{}"));
    assert_eq!(first.len(), 1);
    assert!(lacks(&new, &old).is_none());
}
