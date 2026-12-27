mod of_index;

use std::collections::{BTreeMap, BTreeSet};

use rstest::rstest;
use serde_json::Map;

use super::{ALLOCATION, Allocation, Enable, OfIndex, REBALANCE, Rebalance};
use crate::state::{
    ClusterState, Command, CopyOf, IndexShards, Member, Metadata,
    diff::MetadataDiff,
    explain::{Ask, Deciders},
    transient::Transient,
};

/// One minute, the `delayed_timeout` of the index.
const DELAY: u64 = 60_000;

fn member(id: &str, version: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        raft_id: crate::raft_id(id),
        roles: vec!["data".to_owned()],
        version: version.to_owned(),
        ..Member::default()
    }
}

/// Applies commands at rising versions.
struct Log {
    state: ClusterState,
    version: u64,
}

impl Log {
    /// A cluster of `nodes`, all running `version`.
    fn of(nodes: &[&str], version: &str) -> Self {
        let mut log = Self {
            state: ClusterState::default(),
            version: 0,
        };
        for id in nodes {
            log.apply(&Command::Join(member(id, version)));
        }
        log
    }

    fn apply(&mut self, command: &Command) {
        self.version += 1;
        self.state.apply(command, self.version);
    }

    /// Publishes `enable` and an index of `shards` shards and `replicas` replicas.
    fn publish(&mut self, enable: Enable, shards: u32, replicas: u32) {
        self.publish_with(enable, OfIndex::default(), shards, replicas);
    }

    /// The same with what the index says for itself.
    fn publish_with(&mut self, enable: Enable, of_index: OfIndex, shards: u32, replicas: u32) {
        self.apply(&Command::Metadata(Metadata {
            enable,
            indices: BTreeMap::from([(
                "u1".to_owned(),
                IndexShards {
                    name: "logs".to_owned(),
                    shards,
                    replicas,
                    enable: of_index,
                    delayed_ms: DELAY,
                    ..IndexShards::default()
                },
            )]),
            ..Metadata::default()
        }));
    }

    /// Brings every replica in sync, until no copy moves any more.
    fn settle(&mut self) {
        for _ in 0..50 {
            let copying =
                self.state.allocation["u1"]
                    .iter()
                    .zip(0..)
                    .find_map(|(copies, shard)| {
                        let node = copies
                            .replicas
                            .iter()
                            .find(|node| !copies.in_sync.contains(*node))?;
                        Some(CopyOf {
                            uuid: "u1".to_owned(),
                            shard,
                            node: node.clone(),
                            term: copies.term,
                        })
                    });
            match copying {
                Some(copy) => self.apply(&Command::InSync(copy)),
                None => return,
            }
        }
        panic!("the allocation never settled: {:?}", self.state.allocation);
    }

    fn live(&mut self, nodes: &[&str], at: u64) {
        let live: BTreeSet<String> = nodes.iter().map(|node| (*node).to_owned()).collect();
        self.apply(&Command::LiveAt { live, at });
    }

    fn primaries(&self) -> usize {
        self.state.allocation["u1"]
            .iter()
            .filter(|copies| copies.primary.is_some())
            .count()
    }

    fn replicas(&self) -> usize {
        self.state.allocation["u1"]
            .iter()
            .map(|copies| copies.replicas.len())
            .sum()
    }

    fn copies_on(&self, node: &str) -> usize {
        self.state.shards_of(node).len() + self.state.replicas_of(node).len()
    }
}

fn allocation(allocation: Allocation) -> Enable {
    Enable {
        allocation,
        ..Enable::default()
    }
}

fn rebalance(rebalance: Rebalance) -> Enable {
    Enable {
        rebalance,
        ..Enable::default()
    }
}

#[test]
fn the_settings_are_read_in_any_case_and_allow_everything_when_unset() {
    let read = Enable::from_settings(|name| match name {
        ALLOCATION => Some("NEW_PRIMARIES".to_owned()),
        REBALANCE => Some("replicas".to_owned()),
        _ => None,
    });
    assert_eq!(read.allocation, Allocation::NewPrimaries);
    assert_eq!(read.rebalance, Rebalance::Replicas);
    assert!(Enable::from_settings(|_| None).is_default());
}

#[rstest]
#[case::all(Allocation::All, 2, 2)]
#[case::primaries(Allocation::Primaries, 2, 0)]
#[case::new_primaries(Allocation::NewPrimaries, 2, 0)]
#[case::none(Allocation::None, 0, 0)]
fn a_new_index_gets_only_the_copies_allowed(
    #[case] allowed: Allocation,
    #[case] primaries: usize,
    #[case] replicas: usize,
) {
    let mut log = Log::of(&["a", "b"], "6.0.0");
    log.publish(allocation(allowed), 2, 1);
    assert_eq!((log.primaries(), log.replicas()), (primaries, replicas));
    // Allowed again, the missing copies are allocated.
    log.publish(Enable::default(), 2, 1);
    assert_eq!((log.primaries(), log.replicas()), (2, 2));
}

#[rstest]
#[case::primaries(Allocation::Primaries, 1)]
#[case::new_primaries(Allocation::NewPrimaries, 0)]
fn a_primary_whose_node_was_removed_is_not_a_new_one(
    #[case] allowed: Allocation,
    #[case] primaries: usize,
) {
    let mut log = Log::of(&["a", "b"], "6.0.0");
    log.publish(allocation(allowed), 1, 0);
    let holder = log.state.allocation["u1"][0].primary.clone().unwrap();
    log.apply(&Command::Remove(holder));
    assert_eq!(log.primaries(), primaries);
}

#[test]
fn a_replica_still_takes_over_when_no_allocation_is_allowed() {
    let mut log = Log::of(&["a", "b"], "6.0.0");
    log.publish(Enable::default(), 1, 1);
    log.settle();
    let copies = log.state.allocation["u1"][0].clone();
    log.publish(allocation(Allocation::None), 1, 1);
    log.live(&[&copies.replicas[0]], 1);
    assert_eq!(
        log.state.allocation["u1"][0].primary.as_ref(),
        Some(&copies.replicas[0])
    );
}

#[test]
fn a_restarted_node_keeps_its_replicas_however_long_it_takes_while_none_may_be_allocated() {
    let mut log = Log::of(&["a", "b", "c"], "6.0.0");
    log.publish(Enable::default(), 1, 1);
    log.settle();
    let replica = log.state.allocation["u1"][0].replicas[0].clone();
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|node| *node != replica)
        .collect();
    log.publish(allocation(Allocation::Primaries), 1, 1);
    log.live(&others, 1);
    log.apply(&Command::Tick(1 + 10 * DELAY));
    assert_eq!(
        log.state.allocation["u1"][0].replicas,
        [replica.as_str()],
        "it waits for its node"
    );
    assert_eq!(log.state.next_expiry(), None, "nothing more to tick for");

    log.publish(Enable::default(), 1, 1);
    assert_ne!(log.state.allocation["u1"][0].replicas, [replica]);
    assert_eq!(log.replicas(), 1, "another node takes it once allowed");
}

#[rstest]
#[case::all(Rebalance::All, 1, true)]
#[case::none(Rebalance::None, 1, false)]
#[case::replicas_have_none_to_move(Rebalance::Replicas, 0, false)]
#[case::primaries(Rebalance::Primaries, 0, true)]
fn a_joining_node_gets_only_the_copies_that_may_be_rebalanced(
    #[case] allowed: Rebalance,
    #[case] replicas: u32,
    #[case] moves: bool,
) {
    let mut log = Log::of(&["a", "b"], "6.0.0");
    log.publish(rebalance(allowed), 6, replicas);
    log.settle();
    log.apply(&Command::Join(member("c", "6.0.0")));
    log.settle();
    assert_eq!(log.copies_on("c") > 0, moves);
}

#[rstest]
#[case::primaries_only(Rebalance::Primaries, true)]
#[case::replicas_only(Rebalance::Replicas, false)]
fn rebalancing_moves_only_the_kind_of_copy_allowed(
    #[case] allowed: Rebalance,
    #[case] primary: bool,
) {
    let mut log = Log::of(&["a", "b"], "6.0.0");
    log.publish(rebalance(allowed), 6, 1);
    log.settle();
    log.apply(&Command::Join(member("c", "6.0.0")));
    let moving: Vec<bool> = log.state.allocation["u1"]
        .iter()
        .filter_map(|copies| {
            let moving = copies.moving.as_ref()?;
            Some(copies.primary.as_ref() == Some(&moving.from))
        })
        .collect();
    assert_eq!(moving, [primary]);
}

#[rstest]
#[case::none(Allocation::None, false)]
#[case::new_primaries(Allocation::NewPrimaries, false)]
#[case::primaries(Allocation::Primaries, true)]
fn a_move_needs_its_copy_to_be_allocatable(#[case] allowed: Allocation, #[case] moves: bool) {
    let mut log = Log::of(&["a"], "6.0.0");
    log.publish(Enable::default(), 4, 0);
    log.publish(allocation(allowed), 4, 0);
    log.apply(&Command::Join(member("b", "6.0.0")));
    log.settle();
    assert_eq!(log.copies_on("b") > 0, moves);
}

#[test]
fn an_older_member_keeps_every_node_allocating_as_before() {
    let mut log = Log::of(&["a", "b"], "6.0.0");
    log.apply(&Command::Join(member("c", "4.1.0")));
    log.publish(allocation(Allocation::None), 2, 1);
    assert_eq!((log.primaries(), log.replicas()), (2, 2));
}

#[test]
fn a_metadata_diff_carries_what_is_allowed_and_the_transient_settings() {
    let old = Metadata::default();
    let new = Metadata {
        enable: allocation(Allocation::None),
        transient: Transient::of(Map::from_iter([("a.b".to_owned(), "1".into())])),
        ..Metadata::default()
    };
    let mut applied = old.clone();
    MetadataDiff::between(&old, &new).apply(&mut applied);
    assert_eq!(applied, new);
    MetadataDiff::between(&new, &old).apply(&mut applied);
    assert_eq!(applied, old);
}

#[rstest]
#[case::all(Allocation::All, false, true, "all allocations are allowed")]
#[case::none(
    Allocation::None,
    true,
    false,
    "no allocations are allowed due to cluster setting [cluster.routing.allocation.enable=none]"
)]
#[case::a_new_primary(
    Allocation::NewPrimaries,
    true,
    true,
    "new primary allocations are allowed"
)]
#[case::not_a_new_primary(
    Allocation::NewPrimaries,
    false,
    false,
    "non-new primary allocations are forbidden due to cluster setting \
     [cluster.routing.allocation.enable=new_primaries]"
)]
#[case::a_primary(Allocation::Primaries, true, true, "primary allocations are allowed")]
#[case::a_replica(
    Allocation::Primaries,
    false,
    false,
    "replica allocations are forbidden due to cluster setting [cluster.routing.allocation.enable=primaries]"
)]
fn allocation_explain_says_why(
    #[case] allowed: Allocation,
    #[case] primary: bool,
    #[case] yes: bool,
    #[case] explanation: &str,
) {
    let mut log = Log::of(&["a", "b"], "6.0.0");
    log.publish(allocation(allowed), 1, 1);
    let mut copies = log.state.allocation["u1"][0].clone();
    copies.replicas.clear();
    if primary {
        copies = crate::state::Copies::default();
    }
    let ask = Ask::Allocate { primary };
    let (uuid, node) = ("u1".to_owned(), "b".to_owned());
    let enable = |deciders: &Deciders<'_>| {
        deciders
            .decide(&uuid, 0, &copies, &node, ask)
            .into_iter()
            .find(|decider| decider.name == "enable")
            .unwrap()
    };
    let decided = enable(&Deciders::new(&log.state));
    assert_eq!(
        (decided.yes, decided.explanation.as_str()),
        (yes, explanation)
    );
    // A reroute command is not stopped.
    let manual = enable(&Deciders::manual(&log.state));
    assert_eq!(
        (manual.yes, manual.explanation.as_str()),
        (
            true,
            "explicitly ignoring any disabling of allocation due to manual allocation commands via the reroute API"
        )
    );
}
