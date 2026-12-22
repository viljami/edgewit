use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use rstest::rstest;

use super::{
    super::{
        Change, PrimaryTerms, Shard, Start, Terms,
        replica::{Replication, Replicator},
    },
    Checkpoint, Repair, Source,
};
use crate::{
    error::IndexError,
    wal::{Op, Record},
};

mod failovers;

const MEMORY: usize = 15 << 20;

fn is_other_repair(answer: &std::io::Result<()>) {
    let refused = answer.as_ref().unwrap_err().to_string();
    assert_eq!(refused, "this copy is not the one this repair started with");
}

/// The term a copy leads its shard in; 0 while another copy does.
#[derive(Debug, Default)]
struct Leading(AtomicU64);

impl PrimaryTerms for Leading {
    fn primary_term(&self, _: &str, _: u32) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    fn leads(&self, _: &str, _: u32) -> Option<u64> {
        Some(self.0.load(Ordering::Relaxed)).filter(|term| *term > 0)
    }
}

/// Keeps the records a primary writes, for the test to deliver.
#[derive(Debug, Default)]
struct Outbox(Mutex<Vec<Record>>);

impl Replicator for Outbox {
    fn replicate(&self, _: &str, _: u32, records: &[Record]) -> Result<u64, IndexError> {
        self.0.lock().unwrap().extend_from_slice(records);
        Ok(0)
    }

    fn active_copies(&self, _: &str, _: u32) -> u64 {
        1
    }

    fn refresh(&self, _: &str, _: u32) {}

    fn published(&self, _: &str, _: u32) {}
}

/// One copy of a shard on a node of its own.
struct Copy {
    shard: Shard,
    leading: Arc<Leading>,
    outbox: Arc<Outbox>,
    dir: tempfile::TempDir,
}

impl Copy {
    fn new() -> Self {
        Self::at(tempfile::tempdir().unwrap())
    }

    fn at(dir: tempfile::TempDir) -> Self {
        let (leading, outbox) = (Arc::new(Leading::default()), Arc::new(Outbox::default()));
        let terms = Terms::default();
        terms.set(leading.clone());
        let shard = Shard::open(
            Path::new(dir.path()),
            MEMORY,
            &crate::mapping::Mappings::default(),
        )
        .unwrap()
        .with_term("uuid", terms)
        .with_replication(Some(Replication {
            uuid: "uuid".to_owned(),
            to: outbox.clone(),
            segments: false,
        }));
        Self {
            shard,
            leading,
            outbox,
            dir,
        }
    }

    /// An empty copy, ready for the whole copy `id`.
    fn emptied(id: &str) -> Self {
        let copy = Self::new();
        copy.shard.start_over(&Repair {
            id: id.to_owned(),
            ..Repair::default()
        });
        copy
    }

    /// The copy as it is after its node was killed.
    fn restarted(self) -> Self {
        drop(self.shard);
        Self::at(self.dir)
    }

    /// Makes it the primary of `term`, or a replica with 0.
    fn lead(&self, term: u64) {
        self.leading.0.store(term, Ordering::Relaxed);
    }

    /// Writes `source` to document `id`, or deletes it without one; returns the records its replicas should get.
    fn write(&self, id: &str, source: Option<&str>) -> Vec<Record> {
        let change = source.map_or(Change::Delete, |source| Change::Index(source.to_owned()));
        self.shard.write(id, |_| Ok(change)).unwrap();
        std::mem::take(&mut *self.outbox.0.lock().unwrap())
    }

    /// Every document as `(id, source, version, _seq_no)`, sorted by id.
    fn docs(&self) -> Vec<(String, Option<String>, u64, u64)> {
        let (records, _) = self.shard.snapshot().unwrap();
        let mut docs: Vec<_> = records
            .into_iter()
            .map(|record| (record.id, record.source, record.version, record.seq_no))
            .collect();
        docs.sort();
        docs
    }

    /// Takes part `at` of `source`, cut into parts of two records, as the repair `id`: a catch-up of a copy that said
    /// it holds `held`, or a whole copy.
    fn take(
        &self,
        source: &Source,
        held: Option<&Checkpoint>,
        at: usize,
        id: &str,
    ) -> std::io::Result<()> {
        let part = source.records.chunks(2).nth(at).unwrap_or_default();
        let last = at + 1 == parts(source);
        let repair = Some(Repair {
            id: id.to_owned(),
            from: held.copied().filter(|_| at == 0),
            last,
            starts: source.starts.clone(),
        });
        if held.is_some() {
            let next = last.then_some(source.next_seq_no);
            self.shard.catch_up(part, next, source.term, repair)
        } else {
            self.shard
                .restore(part, source.next_seq_no, source.term, repair)
        }
    }

    /// Takes every part of `source`.
    fn take_all(&self, source: &Source, held: Option<&Checkpoint>, id: &str) {
        for at in 0..parts(source) {
            self.take(source, held, at, id).unwrap();
        }
    }
}

/// How many parts of two records `source` makes: one when there is nothing to send.
fn parts(source: &Source) -> usize {
    source.records.len().div_ceil(2).max(1)
}

/// A primary of term 1 with the documents `a`, `b` and `c`, and `count` replicas that hold them.
fn shard_with(count: usize) -> (Copy, Vec<Copy>) {
    let primary = Copy::new();
    primary.lead(1);
    let replicas: Vec<Copy> = (0..count).map(|_| Copy::new()).collect();
    for id in ["a", "b", "c"] {
        let records = primary.write(id, Some("{}"));
        for replica in &replicas {
            replica.shard.apply_replicated(&records, 1).unwrap();
        }
    }
    (primary, replicas)
}

/// What `primary` sends `replica` to catch it up, and what the replica held; `None` when it must be copied whole.
fn lacks(primary: &Copy, replica: &Copy) -> Option<(Source, Checkpoint)> {
    let held = replica.shard.checkpoint();
    Some((primary.shard.lacks(&held).unwrap()?, held))
}

fn operations(source: &Source) -> Vec<(u64, Op, &str)> {
    source
        .records
        .iter()
        .map(|record| (record.seq_no, record.op, record.id.as_str()))
        .collect()
}

/// The record of a new document `id` at `seq_no`.
fn record(seq_no: u64, id: &str) -> Record {
    Record {
        seq_no,
        op: Op::Index,
        id: id.to_owned(),
        version: 1,
        source: Some("{}".to_owned()),
        routing: None,
    }
}

#[test]
fn a_replica_of_the_same_term_gets_only_what_it_missed() {
    let (primary, replicas) = shard_with(1);
    primary.write("b", Some(r#"{"n":2}"#));
    primary.write("c", None);
    primary.write("d", Some("{}"));
    // Deletes survive a restart.
    let primary = primary.restarted();
    primary.lead(1);

    let (source, held) = lacks(&primary, &replicas[0]).unwrap();
    assert_eq!(
        operations(&source),
        [
            (3, Op::Index, "b"),
            (4, Op::Delete, "c"),
            (5, Op::Index, "d")
        ]
    );
    replicas[0].take_all(&source, Some(&held), "r");

    assert_eq!(replicas[0].docs(), primary.docs());
    assert_eq!(
        replicas[0].shard.checkpoint(),
        Checkpoint {
            term: 1,
            next_seq_no: 6,
            known: true
        }
    );
}

/// The old primary gave its last write to both replicas; one of them takes over.
#[test]
fn after_a_failover_the_other_copies_get_only_the_new_primarys_writes() {
    let (old, mut replicas) = shard_with(2);
    let (new, other) = (replicas.remove(0), replicas.remove(0));
    old.shard.refresh().unwrap();
    other.shard.refresh().unwrap();
    new.lead(2);
    new.write("a", None);
    new.write("d", Some("{}"));

    // Restarted, so what each one held is read from disk.
    for copy in [old.restarted(), other.restarted()] {
        let (source, held) = lacks(&new, &copy).unwrap();
        assert_eq!(held.term, 1);
        assert_eq!(
            operations(&source),
            [(3, Op::Delete, "a"), (4, Op::Index, "d")]
        );
        copy.take_all(&source, Some(&held), "r");
        assert_eq!(copy.docs(), new.docs());

        // It is a copy like any other now: it takes writes, and can take over in turn.
        copy.shard.apply_replicated(&[record(5, "e")], 2).unwrap();
        copy.lead(3);
        copy.write("f", Some("{}"));
        assert_eq!(
            copy.shard.whole().unwrap().starts,
            [(1, 0), (2, 3), (3, 6)].map(|(term, seq_no)| Start { term, seq_no })
        );
    }
}

#[test]
fn a_new_primary_keeps_where_it_took_over_across_a_restart() {
    let (_, mut replicas) = shard_with(2);
    let (new, other) = (replicas.remove(0), replicas.remove(0));
    new.lead(2);
    let (source, _) = lacks(&new, &other).unwrap();
    assert_eq!(operations(&source), []);

    // Killed right after its first write, without a refresh.
    new.write("d", Some("{}"));
    let new = new.restarted();
    new.lead(2);
    let (source, held) = lacks(&new, &other).unwrap();
    assert_eq!(operations(&source), [(3, Op::Index, "d")]);
    other.take_all(&source, Some(&held), "r");
    assert_eq!(other.docs(), new.docs());
}

/// The old primary's last write reached one replica, and the other one takes over.
#[rstest]
#[case::before_the_new_primary_wrote(0)]
#[case::the_new_primary_reused_its_seq_no(1)]
#[case::the_new_primary_wrote_more(3)]
fn a_replica_with_a_write_the_new_primary_never_got_is_not_caught_up(#[case] writes: u64) {
    let (old, mut replicas) = shard_with(2);
    let (new, other) = (replicas.remove(0), replicas.remove(0));
    let lost = old.write("lost", Some("{}"));
    other.shard.apply_replicated(&lost, 1).unwrap();
    new.lead(2);
    for n in 0..writes {
        new.write(&format!("new{n}"), Some("{}"));
    }

    assert_eq!(lacks(&new, &other), None);
    assert_eq!(lacks(&new, &old), None);
    // Nor does it take the new primary's writes meanwhile.
    for seq_no in [3, 4] {
        let new = record(seq_no, "new");
        let refused = other.shard.apply_replicated(&[new], 2).unwrap_err();
        assert!(
            refused
                .to_string()
                .ends_with(", not 2: it must be recovered first"),
            "{refused}"
        );
    }
}

#[test]
fn a_replica_of_a_term_the_primary_never_saw_is_not_caught_up() {
    let (_, mut replicas) = shard_with(2);
    let (second, third) = (replicas.remove(0), replicas.remove(0));
    second.lead(2);
    second.write("d", Some("{}"));
    // The copy that never heard of term 2 takes over, as when a stale primary is allocated.
    third.lead(3);
    third.write("e", Some("{}"));
    third.write("f", Some("{}"));

    assert_eq!(lacks(&third, &second), None);
}

/// A release before ADR 0128 does not keep its term up to date while it is the primary.
#[test]
fn a_copy_that_does_not_know_its_starts_is_caught_up_only_in_the_same_term() {
    let (primary, _) = shard_with(0);
    let held = |known| Checkpoint {
        term: 1,
        next_seq_no: 2,
        known,
    };
    assert!(primary.shard.lacks(&held(false)).unwrap().is_some());
    primary.lead(2);
    assert!(primary.shard.lacks(&held(false)).unwrap().is_none());
    assert!(primary.shard.lacks(&held(true)).unwrap().is_some());
}

#[rstest]
#[case::a_catch_up(true)]
#[case::a_whole_copy(false)]
fn a_repair_that_is_interrupted_leaves_a_copy_of_no_term(#[case] catch_up: bool) {
    let (primary, mut replicas) = shard_with(1);
    let mut replica = replicas.remove(0);
    for n in 0..6 {
        primary.write(&format!("n{n}"), Some("{}"));
    }
    let (source, held) = if catch_up {
        let (source, held) = lacks(&primary, &replica).unwrap();
        (source, Some(held))
    } else {
        replica = Copy::emptied("r");
        (primary.shard.whole().unwrap(), None)
    };
    let last = parts(&source) - 1;
    assert!(last >= 2, "{source:?}");
    for at in 0..last {
        replica.take(&source, held.as_ref(), at, "r").unwrap();
        let next = replica.shard.checkpoint().next_seq_no;
        assert_eq!(replica.shard.checkpoint().term, 0);
        assert_eq!(lacks(&primary, &replica), None);
        assert!(
            replica
                .shard
                .apply_replicated(&[record(next, "x")], 1)
                .is_err()
        );
    }
    let replica = replica.restarted();
    assert_eq!(replica.shard.checkpoint().term, 0);
    assert_eq!(lacks(&primary, &replica), None);
    // Nor does it take the rest: it no longer knows which repair it was in.
    is_other_repair(&replica.take(&source, held.as_ref(), last, "r"));

    let replica = Copy::emptied("again");
    replica.take_all(&primary.shard.whole().unwrap(), None, "again");
    assert_eq!(replica.docs(), primary.docs());
    assert_eq!(replica.shard.checkpoint().term, 1);
}

#[test]
fn a_part_of_another_repair_is_refused() {
    let (primary, replicas) = shard_with(1);
    let replica = &replicas[0];
    for n in 0..4 {
        primary.write(&format!("n{n}"), Some("{}"));
    }
    let (source, held) = lacks(&primary, replica).unwrap();
    replica.take(&source, Some(&held), 0, "first").unwrap();
    is_other_repair(&replica.take(&source, Some(&held), 1, "other"));
    // Neither does a second catch-up start on what the first one left.
    is_other_repair(&replica.take(&source, Some(&held), 0, "other"));
    // Nor a part of a primary of an older release, which names none.
    let part = &source.records[2..];
    is_other_repair(&replica.shard.restore(part, 7, 1, None));
    is_other_repair(&replica.shard.catch_up(part, Some(7), 1, None));
    replica.take(&source, Some(&held), 1, "first").unwrap();
    assert_eq!(replica.docs(), primary.docs());
}

#[test]
fn a_copy_that_no_longer_holds_what_it_said_is_not_caught_up() {
    let (primary, replicas) = shard_with(1);
    primary.write("d", Some("{}"));
    let (source, held) = lacks(&primary, &replicas[0]).unwrap();
    let emptied = Copy::new();
    is_other_repair(&emptied.take(&source, Some(&held), 0, "r"));
    assert_eq!(emptied.shard.checkpoint().next_seq_no, 0);
}

/// A primary of a release before ADR 0128 names no repair: every part of its whole copy counts as the last.
#[test]
fn a_primary_of_an_older_release_still_repairs_a_copy() {
    let (primary, _) = shard_with(0);
    let (records, next) = primary.shard.snapshot().unwrap();
    let copy = Copy::new();
    for part in records.chunks(2) {
        copy.shard.restore(part, next, 1, None).unwrap();
    }
    assert_eq!(copy.docs(), primary.docs());
    let held = copy.shard.checkpoint();
    assert_eq!((held.term, held.known), (1, false));

    let missed = primary.write("d", Some("{}"));
    copy.shard.catch_up(&missed, Some(4), 1, None).unwrap();
    assert_eq!(copy.docs(), primary.docs());
    assert_eq!(copy.shard.checkpoint().term, 1);
    // It catches up only copies of its own term.
    is_other_repair(&copy.shard.catch_up(&[], Some(4), 2, None));
}

#[test]
fn a_copy_that_is_not_the_primary_writes_and_repairs_nothing() {
    let (_, replicas) = shard_with(1);
    let shard = &replicas[0].shard;
    let refused = shard
        .write("x", |_| Ok(Change::Index("{}".to_owned())))
        .unwrap_err();
    assert_eq!(
        refused.reason,
        "[uuid][0] this node no longer holds the primary"
    );
    assert_eq!(shard.whole().unwrap_err(), refused);
    assert_eq!(shard.checkpoint().next_seq_no, 3);
}

#[test]
fn a_primary_that_no_longer_keeps_the_deletes_does_not_catch_up() {
    let (primary, _) = shard_with(0);
    let copy = Copy::emptied("r");
    copy.take_all(&primary.shard.whole().unwrap(), None, "r");
    copy.lead(2);
    // A copy restored whole keeps deletes only from its own next `_seq_no` on.
    let at = |next_seq_no| Checkpoint {
        term: 1,
        next_seq_no,
        known: true,
    };
    assert_eq!(copy.shard.lacks(&at(2)).unwrap(), None);
    assert!(copy.shard.lacks(&at(3)).unwrap().is_some());
}
