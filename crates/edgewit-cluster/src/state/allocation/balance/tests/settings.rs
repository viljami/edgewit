//! What the cluster settings change (ADR 0458).

use std::collections::BTreeMap;

use rstest::rstest;

use super::{Log, member};
use crate::state::{
    Command,
    balancing::{Allow, Balancing, First, ONE, Primaries},
};

impl Log {
    fn set(&mut self, balancing: Balancing) {
        let mut metadata = self.state.metadata.clone();
        metadata.balancing = balancing;
        self.apply(&Command::Metadata(metadata));
    }

    /// Lets `moving` copies leave their nodes at once.
    fn move_at_once(&mut self, moving: usize) {
        let mut metadata = self.state.metadata.clone();
        metadata.copying.moving = Some(moving);
        self.apply(&Command::Metadata(metadata));
    }

    /// How many primaries of index `uuid` each node holds.
    fn primaries(&self, uuid: &str) -> BTreeMap<&str, usize> {
        let nodes = self.state.members.keys();
        let mut held: BTreeMap<&str, usize> = nodes.map(|node| (node.as_str(), 0)).collect();
        for primary in self.state.allocation[uuid]
            .iter()
            .filter_map(|copies| copies.primary.as_ref())
        {
            *held.get_mut(primary.as_str()).expect("a member") += 1;
        }
        held
    }

    /// Node `id` joins.
    fn join(&mut self, id: &str) {
        self.apply(&Command::Join(member(id, "99.0.0")));
    }
}

#[test]
fn a_new_index_goes_to_the_fuller_nodes_too() {
    let mut log = Log::new(&["a", "b"]);
    log.old_on_a(20);
    log.set(Balancing {
        at_once: 0,
        ..Balancing::default()
    });

    log.index("new", 4, 0, -1);

    // By the weights alone, `b` takes all four.
    assert_eq!(log.held("new"), BTreeMap::from([("a", 2), ("b", 2)]));
}

#[rstest]
#[case::by_default(450_000, 550_000, ONE, 1)]
#[case::less_than_one_counts_as_one(450_000, 550_000, 0, 1)]
#[case::a_high_threshold(450_000, 550_000, 4 * ONE, 0)]
#[case::half_of_it(450_000, 550_000, 2 * ONE, 1)]
#[case::no_weight_of_the_index(ONE, 0, ONE, 1)]
fn a_copy_moves_past_the_threshold(
    #[case] shard: u64,
    #[case] index: u64,
    #[case] threshold: u64,
    #[case] moves: usize,
) {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        shard,
        index,
        threshold,
        ..Balancing::default()
    });
    log.index("one", 3, 0, -1);

    log.join("b");

    assert_eq!(log.settle(), moves);
}

/// Without a weight of the index, its copies may stay together as long as the nodes hold as many.
#[rstest]
#[case::the_index_weighs(550_000, true)]
#[case::it_does_not(0, false)]
fn an_index_is_spread_when_it_weighs(#[case] index: u64, #[case] spread: bool) {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        at_once: 0,
        ..Balancing::default()
    });
    log.index("one", 4, 0, -1);
    log.join("b");
    log.index("two", 4, 0, 0);
    let two = log.held("two");
    assert_eq!(two, BTreeMap::from([("a", 2), ("b", 2)]));

    log.set(Balancing {
        index,
        threshold: ONE,
        ..Balancing::default()
    });
    log.settle();

    let one = log.held("one");
    assert_eq!(one["a"] == 2, spread || one["b"] == 2, "{one:?}");
    let total = |node| log.held("one")[node] + log.held("two")[node];
    assert_eq!((total("a"), total("b")), (4, 4));
}

#[rstest]
#[case::none(0, 0)]
#[case::one(1, 1)]
#[case::by_default(2, 2)]
#[case::three(3, 3)]
#[case::as_many_as_help(-1, 5)]
fn as_many_copies_move_at_a_time_as_set(#[case] at_once: i32, #[case] moving: usize) {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        at_once,
        ..Balancing::default()
    });
    log.index("one", 10, 0, -1);

    log.join("b");

    assert_eq!(log.state.moving(), moving);
    let waits = log
        .state
        .waits()
        .map(|waits| (waits.decider, waits.throttled));
    let throttled = (at_once >= 0).then_some(("concurrent_rebalance", true));
    assert_eq!(waits, throttled);
}

/// Index `one` has a replica no node is left for, or a primary.
#[rstest]
#[case::a_replica(Allow::IndicesAllActive, 1, false)]
#[case::a_replica_is_no_primary(Allow::IndicesPrimariesActive, 1, true)]
#[case::always(Allow::Always, 1, true)]
#[case::a_primary(Allow::IndicesPrimariesActive, 3, false)]
#[case::always_without_a_primary(Allow::Always, 3, true)]
fn copies_move_while_others_miss_when_allowed(
    #[case] allow: Allow,
    #[case] shards: u32,
    #[case] moves: bool,
) {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        allow,
        ..Balancing::default()
    });
    log.index("many", 4, 0, -1);
    // One shard has two replicas, so three copies for two nodes; three shards have none, at most one on a node.
    let replicas = if shards == 1 { 2 } else { 0 };
    log.index("one", shards, replicas, 1);

    log.join("b");
    log.settle_replicas_of("one");

    let moving = log.state.allocation["many"].iter();
    let moving = moving.filter(|copies| copies.moving.is_some()).count();
    assert_eq!(moving > 0, moves, "{:?}", log.state.allocation);
}

#[test]
fn the_primaries_of_an_index_are_spread_when_asked() {
    let mut log = Log::new(&["a"]);
    log.index("one", 4, 1, -1);
    for id in ["b", "c"] {
        log.join(id);
        log.settle();
    }
    let spread = |log: &Log| {
        let held = log.primaries("one");
        held.values().max().expect("nodes") - held.values().min().expect("nodes")
    };
    assert!(spread(&log) > 1, "{:?}", log.primaries("one"));

    let primaries = Primaries {
        of_index: true,
        all: false,
    };
    log.set(Balancing {
        primaries,
        ..Balancing::default()
    });
    log.settle();

    assert!(spread(&log) <= 1, "{:?}", log.primaries("one"));
}

/// Two indices with a primary each on `a`, and none on `b`: a move for the weights leaves the primaries even.
#[rstest]
#[case::by_weight_alone(false, false, 1)]
#[case::one_of_each_index_is_even(true, false, 0)]
#[case::two_in_all_are_not(false, true, 1)]
fn no_move_for_the_weights_makes_primaries_uneven(
    #[case] of_index: bool,
    #[case] all: bool,
    #[case] moves: usize,
) {
    let mut log = Log::new(&["a"]);
    log.index("one", 1, 0, -1);
    log.index("two", 1, 0, -1);
    log.set(Balancing {
        primaries: Primaries { of_index, all },
        ..Balancing::default()
    });

    log.join("b");

    assert_eq!(log.settle(), moves);
}

/// `a` has `of_a` primaries, `b` has `of_b`, and `c` none.
#[rstest]
#[case::the_emptiest_node(4, 2, "c")]
#[case::the_first_of_equals(2, 0, "b")]
fn a_primary_goes_where_the_difference_is_largest(
    #[case] of_a: usize,
    #[case] of_b: usize,
    #[case] to: &str,
) {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        at_once: 0,
        ..Balancing::default()
    });
    let shards = u32::try_from(of_a + of_b).expect("few");
    log.index("one", shards, 0, -1);
    log.join("b");
    log.join("c");
    let copies = log.state.allocation.get_mut("one").expect("the index");
    for copies in &mut copies[of_a..] {
        copies.primary = Some("b".to_owned());
    }

    log.set(Balancing {
        primaries: Primaries {
            of_index: true,
            all: false,
        },
        threshold: 100 * ONE,
        at_once: 1,
        ..Balancing::default()
    });

    let moving = log.state.allocation["one"].iter();
    let moving: Vec<_> = moving.filter_map(|copies| copies.moving.clone()).collect();
    assert_eq!(moving.len(), 1);
    assert_eq!((&*moving[0].from, &*moving[0].to), ("a", to));
}

#[test]
fn of_equally_uneven_indices_the_first_moves() {
    let mut log = Log::new(&["a"]);
    log.index("one", 2, 0, -1);
    log.index("two", 2, 0, -1);
    log.set(Balancing {
        at_once: 1,
        ..Balancing::default()
    });

    log.join("b");

    let moves = |uuid: &str| {
        log.state.allocation[uuid]
            .iter()
            .any(|c| c.moving.is_some())
    };
    assert_eq!((moves("one"), moves("two")), (true, false));
}

/// Two shards with three copies each, for three nodes: every node takes one copy of each, and `a` both primaries.
#[rstest]
#[case::by_default(false, 2)]
#[case::when_asked(true, 1)]
fn new_primaries_are_spread_only_when_asked(#[case] of_index: bool, #[case] of_a: usize) {
    let mut log = Log::new(&["a", "b", "c"]);
    log.set(Balancing {
        primaries: Primaries {
            of_index,
            all: false,
        },
        ..Balancing::default()
    });

    log.index("one", 2, 2, -1);

    assert_eq!(log.primaries("one")["a"], of_a);
}

/// Two indices with one primary each more on `a` than on `b`: together two.
#[rstest]
#[case::of_each_index(true, false, 0)]
#[case::of_all(false, true, 1)]
#[case::of_both(true, true, 1)]
fn all_primaries_are_spread_apart_from_those_of_each_index(
    #[case] of_index: bool,
    #[case] all: bool,
    #[case] moves: usize,
) {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        at_once: 0,
        ..Balancing::default()
    });
    log.index("one", 1, 0, -1);
    log.index("two", 1, 0, -1);
    log.join("b");
    log.settle();

    log.set(Balancing {
        primaries: Primaries { of_index, all },
        threshold: 100 * ONE,
        ..Balancing::default()
    });

    assert_eq!(log.settle(), moves);
}

/// Three primaries on `a` and one on `b`: two is each node's share, so three is that and half as much again.
#[rstest]
#[case::none(0, 1)]
#[case::a_half(500_000, 1)]
#[case::more_than_a_half(510_000, 0)]
fn a_node_may_hold_more_primaries_by_the_buffer(#[case] buffer: u64, #[case] moves: usize) {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        at_once: 0,
        ..Balancing::default()
    });
    log.index("one", 3, 0, -1);
    log.join("b");
    log.index("two", 1, 0, -1);
    assert_eq!(log.primaries("two")["b"], 1);

    log.set(Balancing {
        primaries: Primaries {
            of_index: false,
            all: true,
        },
        buffer,
        threshold: 100 * ONE,
        ..Balancing::default()
    });

    assert_eq!(log.settle(), moves);
}

#[test]
fn a_new_primary_goes_where_fewer_are_when_they_are_spread() {
    let mut log = Log::new(&["a", "b"]);
    log.index("one", 1, 0, -1);
    assert_eq!(log.primaries("one")["a"], 1);
    log.set(Balancing {
        primaries: Primaries {
            of_index: true,
            all: false,
        },
        // `b` weighs more by its copies, and `a` by its primaries.
        shard: 0,
        ..Balancing::default()
    });

    log.index("two", 1, 0, -1);

    assert_eq!(log.primaries("two")["b"], 1);
}

#[rstest]
#[case::no_preference(First::NoPreference, false)]
#[case::replica(First::Replica, false)]
#[case::primary(First::Primary, true)]
fn the_copy_that_leaves_first_is_as_set(#[case] first: First, #[case] primary: bool) {
    let mut log = Log::new(&["a", "b"]);
    let balancing = Balancing {
        first,
        at_once: 0,
        primaries: Primaries {
            of_index: true,
            all: false,
        },
        ..Balancing::default()
    };
    log.set(balancing);
    log.move_at_once(1);
    log.index("one", 2, 1, -1);
    log.settle();
    let of_a = log.primaries("one")["a"];
    assert_eq!(of_a, 1, "`a` has a primary and a replica");
    log.join("c");

    log.exclude("a");

    let moving = log.state.allocation["one"].iter();
    let moving: Vec<bool> = moving
        .filter(|copies| copies.moving.is_some())
        .map(|copies| copies.primary.as_deref() == Some("a"))
        .collect();
    assert_eq!(moving, [primary]);
}

#[rstest]
#[case::by_default(false, 1)]
#[case::apart(true, 0)]
fn nodes_of_one_host_share_no_shard_when_told(#[case] by_host: bool, #[case] replicas: usize) {
    let mut log = Log::new(&[]);
    log.set(Balancing {
        by_host,
        ..Balancing::default()
    });
    for (id, port) in [("a", 1), ("b", 2)] {
        let mut member = member(id, "99.0.0");
        member.transport = format!("10.0.0.1:{port}");
        log.apply(&Command::Join(member));
    }

    log.index("one", 1, 1, -1);
    assert_eq!(log.state.allocation["one"][0].replicas.len(), replicas);

    let mut other = member("c", "99.0.0");
    other.transport = "10.0.0.2:1".to_owned();
    log.apply(&Command::Join(other));
    assert_eq!(log.state.allocation["one"][0].replicas.len(), 1);
}

#[test]
fn with_an_older_member_the_settings_wait() {
    let mut log = Log::new(&["a"]);
    log.set(Balancing {
        at_once: 5,
        ..Balancing::default()
    });
    log.index("one", 10, 0, -1);

    log.apply(&Command::Join(member("b", "9.0.0")));

    assert_eq!(log.state.moving(), 1);
    assert!(log.state.waits().is_some_and(|waits| waits.throttled));
}
