use std::collections::BTreeMap;

use crate::state::{
    ClusterState, Command, CopyOf, IndexShards, Member, Metadata, filter::Filters, limit::PerNode,
};

fn member(id: &str, version: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: format!("node-{id}"),
        raft_id: crate::raft_id(id),
        roles: vec!["cluster_manager".to_owned(), "data".to_owned()],
        version: version.to_owned(),
        ..Member::default()
    }
}

/// A cluster and the version of its last command.
struct Log {
    state: ClusterState,
    version: u64,
}

impl Log {
    /// Nodes `ids`, all running a release that weighs each index's copies.
    fn new(ids: &[&str]) -> Self {
        let mut log = Self {
            state: ClusterState::default(),
            version: 0,
        };
        for id in ids {
            log.apply(&Command::Join(member(id, "99.0.0")));
        }
        log
    }

    fn apply(&mut self, command: &Command) {
        self.version += 1;
        self.state.apply(command, self.version);
    }

    /// Adds or changes index `uuid`: its primaries, with at most `per_node` on a node.
    fn index(&mut self, uuid: &str, shards: u32, replicas: u32, per_node: i32) {
        let mut metadata = self.state.metadata.clone();
        let index = IndexShards {
            name: uuid.to_owned(),
            shards,
            replicas,
            per_node: PerNode(per_node),
            ..IndexShards::default()
        };
        metadata.indices.insert(uuid.to_owned(), index);
        self.apply(&Command::Metadata(metadata));
    }

    /// Adds index `old` with `shards` shards, all kept on node `a`.
    fn old_on_a(&mut self, shards: u32) {
        let mut metadata = self.state.metadata.clone();
        let name = "index.routing.allocation.require._name";
        let index = IndexShards {
            name: "old".to_owned(),
            shards,
            filters: Filters::from_settings("index.routing.allocation.", [(name, "node-a")]),
            ..IndexShards::default()
        };
        metadata.indices.insert("old".to_owned(), index);
        self.apply(&Command::Metadata(metadata));
        assert_eq!(self.held("old")["a"], shards as usize);
    }

    /// Brings every copy in sync until nothing moves any more; how many moves that took.
    fn settle(&mut self) -> usize {
        let mut moves = 0;
        for _ in 0..100 {
            moves += self.state.moving();
            let behind = self.state.allocation.iter().flat_map(|(uuid, shards)| {
                shards.iter().zip(0..).flat_map(move |(copies, shard)| {
                    let replicas = copies.replicas.iter();
                    let behind = replicas.filter(|node| !copies.in_sync.contains(*node));
                    behind.map(move |node| CopyOf {
                        uuid: uuid.clone(),
                        shard,
                        node: node.clone(),
                        term: copies.term,
                    })
                })
            });
            let behind: Vec<CopyOf> = behind.collect();
            if behind.is_empty() {
                return moves;
            }
            for copy in behind {
                self.apply(&Command::InSync(copy));
            }
        }
        panic!("copies keep moving: {:?}", self.state.allocation);
    }

    /// Brings the new replicas of index `uuid` in sync, once.
    fn settle_replicas_of(&mut self, uuid: &str) {
        let shards = self.state.allocation[uuid].iter().zip(0..);
        let behind = shards.flat_map(|(copies, shard)| {
            copies.replicas.iter().map(move |node| CopyOf {
                uuid: uuid.to_owned(),
                shard,
                node: node.clone(),
                term: copies.term,
            })
        });
        for copy in behind.collect::<Vec<_>>() {
            self.apply(&Command::InSync(copy));
        }
    }

    /// Keeps every index off node `id`.
    fn exclude(&mut self, id: &str) {
        let mut metadata = self.state.metadata.clone();
        let prefix = "cluster.routing.allocation.";
        let name = format!("{prefix}exclude._name");
        let node = format!("node-{id}");
        metadata.filters = Filters::from_settings(prefix, [(name.as_str(), node.as_str())]);
        self.apply(&Command::Metadata(metadata));
    }

    /// How many copies of index `uuid` each node holds.
    fn held(&self, uuid: &str) -> BTreeMap<&str, usize> {
        let nodes = self.state.members.keys();
        let mut held: BTreeMap<&str, usize> = nodes.map(|node| (node.as_str(), 0)).collect();
        for copies in &self.state.allocation[uuid] {
            for node in copies.primary.iter().chain(&copies.replicas) {
                *held.get_mut(node.as_str()).unwrap() += 1;
            }
        }
        held
    }
}

#[test]
fn a_new_index_is_spread_over_every_node_also_the_fuller_ones() {
    let mut log = Log::new(&["a", "b"]);
    log.old_on_a(2);

    log.index("new", 4, 0, -1);

    // By the totals alone, `b` takes three of the four.
    assert_eq!(log.held("new"), BTreeMap::from([("a", 2), ("b", 2)]));
}

#[test]
fn each_index_is_evened_out_over_a_node_that_joins() {
    let mut log = Log::new(&["a", "b"]);
    log.index("one", 6, 0, -1);
    log.index("two", 6, 0, -1);
    log.settle();

    log.apply(&Command::Join(member("c", "99.0.0")));
    let moves = log.settle();

    let even = BTreeMap::from([("a", 2), ("b", 2), ("c", 2)]);
    assert_eq!((log.held("one"), log.held("two")), (even.clone(), even));
    assert_eq!(moves, 4, "no copy moves twice");
}

#[test]
fn with_an_older_member_the_totals_alone_count() {
    let mut log = Log::new(&["a"]);
    log.apply(&Command::Join(member("b", "6.0.0")));
    log.old_on_a(2);

    log.index("new", 4, 0, 1);

    assert_eq!(log.held("new"), BTreeMap::from([("a", 1), ("b", 3)]));
}

#[test]
fn an_index_keeps_to_its_limit_and_the_rest_waits() {
    let mut log = Log::new(&["a", "b"]);

    log.index("one", 4, 0, 1);

    assert_eq!(log.held("one"), BTreeMap::from([("a", 1), ("b", 1)]));

    log.apply(&Command::Join(member("c", "99.0.0")));
    assert_eq!(
        log.held("one"),
        BTreeMap::from([("a", 1), ("b", 1), ("c", 1)])
    );

    log.index("one", 4, 0, 0);
    assert_eq!(log.held("one").values().sum::<usize>(), 4, "0 is no limit");
}

#[test]
fn a_lowered_limit_moves_copies_off() {
    let mut log = Log::new(&["a"]);
    log.index("one", 2, 0, -1);
    log.index("two", 4, 0, -1);
    log.apply(&Command::Join(member("b", "99.0.0")));
    log.settle();

    let mut metadata: Metadata = log.state.metadata.clone();
    metadata.per_node = PerNode(3);
    log.apply(&Command::Metadata(metadata));
    log.settle();

    let total = |node| log.held("one")[node] + log.held("two")[node];
    assert_eq!((total("a"), total("b")), (3, 3));
}

#[test]
fn the_most_uneven_index_moves_first() {
    let mut log = Log::new(&["a", "b"]);
    for (index, shards) in [("aa", 4), ("mm", 8), ("zz", 4)] {
        log.index(index, shards, 0, -1);
    }
    log.settle();

    log.apply(&Command::Join(member("c", "99.0.0")));
    let moving = |uuid: &str| {
        log.state.allocation[uuid]
            .iter()
            .any(|c| c.moving.is_some())
    };
    // After its first move, `mm` still is the most uneven.
    assert_eq!(["aa", "mm", "zz"].map(moving), [false, true, false]);
}

#[test]
fn a_copy_never_moves_to_a_node_that_holds_the_same_shard() {
    let mut log = Log::new(&["a", "b"]);
    log.old_on_a(4);
    log.index("new", 1, 1, -1);

    // `a` is far heavier, and `b` holds the other copy.
    assert_eq!(log.settle(), 0, "the replica starts, and nothing moves");
    assert_eq!(log.held("new"), BTreeMap::from([("a", 1), ("b", 1)]));
    assert!(log.state.allocation["new"][0].moving.is_none());
}

#[test]
fn a_replica_not_yet_copied_goes_before_a_complete_one() {
    let mut log = Log::new(&["a", "b", "c"]);
    log.index("one", 1, 2, -1);
    let copies = &mut log.state.allocation.get_mut("one").expect("the index")[0];
    let older = copies.replicas[0].clone();
    let newer = copies.replicas[1].clone();
    copies.in_sync = std::iter::once(newer.clone()).collect();

    log.index("one", 1, 1, -1);

    let copies = &log.state.allocation["one"][0];
    assert_eq!(copies.replicas, [newer], "without {older}");
}

mod settings;
