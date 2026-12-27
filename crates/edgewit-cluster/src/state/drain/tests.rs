use rstest::rstest;

use super::*;
use crate::state::{
    Command, CopyOf, IndexShards, Metadata,
    explain::{Ask, Deciders},
};

fn attributes(given: &[(&str, &str)]) -> BTreeMap<String, String> {
    let given = given.iter();
    given
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn blue() -> Drains {
    Drains(vec![attributes(&[("color", "blue")])])
}

fn member(id: &str, color: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        roles: vec!["data".to_owned()],
        version: "99.0.0".to_owned(),
        attributes: attributes(&[("color", color), ("rack", "r1")]),
        ..Member::default()
    }
}

/// A cluster whose replicas are in sync as soon as they are placed, and which carries out one step after the other.
struct Cluster {
    state: ClusterState,
    metadata: Metadata,
}

impl Cluster {
    /// Nodes `a` and `b`, which are blue, and `c` and `d`, which are green.
    fn start() -> Self {
        let mut state = ClusterState::default();
        for (id, color) in [("a", "blue"), ("b", "blue"), ("c", "green"), ("d", "green")] {
            state.apply(&Command::Join(member(id, color)), 1);
        }
        Self {
            state,
            metadata: Metadata::default(),
        }
    }

    /// Adds index `uuid` with four shards.
    fn index(&mut self, uuid: &str, replicas: u32) {
        let index = IndexShards {
            name: uuid.to_owned(),
            shards: 4,
            replicas,
            ..IndexShards::default()
        };
        self.metadata.indices.insert(uuid.to_owned(), index);
        self.settle();
    }

    fn drain(&mut self, drains: Drains) {
        self.metadata.drains = drains;
        self.settle();
    }

    fn settle(&mut self) {
        let command = Command::Metadata(self.metadata.clone());
        self.state.apply(&command, 1);
        for _ in 0..50 {
            for copy in self.waiting() {
                self.state.apply(&Command::InSync(copy), 1);
            }
        }
        assert_eq!(self.waiting(), [], "still moving");
    }

    fn waiting(&self) -> Vec<CopyOf> {
        let shards = self.state.allocation.iter();
        let shards = shards.flat_map(|(uuid, shards)| (0..).zip(shards).map(move |at| (uuid, at)));
        shards
            .flat_map(|(uuid, (shard, copies))| {
                let missing = copies.replicas.iter();
                let missing = missing.filter(|node| !copies.in_sync.contains(*node));
                missing.map(move |node| CopyOf {
                    uuid: uuid.clone(),
                    shard,
                    node: node.clone(),
                    term: copies.term,
                })
            })
            .collect()
    }

    /// How many primaries, and how many copies in all, the nodes of `ids` have.
    fn held(&self, ids: &[&str]) -> (usize, usize) {
        let on = |id: &&str| {
            let primaries = self.state.shards_of(id).len();
            (primaries, primaries + self.state.replicas_of(id).len())
        };
        let counts = ids.iter().map(on);
        counts.fold((0, 0), |sum, count| (sum.0 + count.0, sum.1 + count.1))
    }
}

#[rstest]
#[case::one_attribute(&[("color", "blue")], true)]
#[case::both(&[("color", "blue"), ("rack", "r1")], true)]
#[case::another_value(&[("color", "green")], false)]
#[case::one_of_two(&[("color", "blue"), ("rack", "r2")], false)]
#[case::unknown(&[("zone", "blue")], false)]
fn a_node_is_meant_by_all_the_attributes(#[case] given: &[(&str, &str)], #[case] covered: bool) {
    let drains = Drains(vec![attributes(given)]);

    assert_eq!(drains.cover(&member("a", "blue")), covered);
}

#[test]
fn one_of_several_deployments_is_enough() {
    let drains = Drains(vec![
        attributes(&[("color", "red")]),
        attributes(&[("color", "blue")]),
    ]);

    assert!(drains.cover(&member("a", "blue")));
    assert!(!Drains::default().cover(&member("a", "blue")));
}

#[test]
fn the_primaries_leave_and_come_back() {
    let mut cluster = Cluster::start();
    cluster.index("u1", 0);
    assert_eq!(cluster.held(&["a", "b"]), (2, 2));

    cluster.drain(blue());
    let drained = (cluster.held(&["a", "b"]), cluster.held(&["c", "d"]));
    cluster.drain(Drains::default());

    assert_eq!(drained, ((0, 0), (4, 4)));
    assert_eq!(cluster.held(&["a", "b"]), (2, 2));
}

#[test]
fn replicas_stay_and_still_come() {
    let mut cluster = Cluster::start();
    cluster.index("u1", 1);

    cluster.drain(blue());
    cluster.index("u2", 1);

    // Of sixteen copies, even enough to stay.
    assert_eq!(cluster.held(&["a", "b"]), (0, 7));
}

#[test]
fn a_new_primary_waits_when_every_node_is_drained() {
    let mut cluster = Cluster::start();
    cluster.index("u1", 0);

    cluster.drain(Drains(vec![attributes(&[("rack", "r1")])]));
    cluster.index("u2", 0);

    let new = cluster.state.allocation["u2"].iter();
    assert!(new.clone().all(|copies| copies.primary.is_none()));
    // What has nowhere to go stays where it is.
    assert_eq!(cluster.held(&["a", "b", "c", "d"]), (4, 4));
}

#[test]
fn nobody_is_drained_while_a_member_would_not_know() {
    let mut cluster = Cluster::start();
    let old = Member {
        version: "25.0.0".to_owned(),
        ..member("d", "green")
    };
    cluster.state.apply(&Command::Join(old), 1);
    cluster.index("u1", 0);

    cluster.drain(blue());

    assert_eq!(cluster.held(&["a", "b"]), (2, 2));
}

#[rstest]
#[case::a_primary(Ask::Allocate { primary: true }, true)]
#[case::a_replica(Ask::Allocate { primary: false }, false)]
#[case::a_search_copy(Ask::Search, false)]
#[case::the_primary_there(Ask::Remain, true)]
fn a_drained_node_says_why_it_takes_no_primary(#[case] ask: Ask<'_>, #[case] refused: bool) {
    let mut cluster = Cluster::start();
    cluster.index("u1", 0);
    cluster.metadata.drains = blue();
    cluster.state.metadata = cluster.metadata.clone();
    let on_a = |copies: &&crate::state::Copies| copies.primary.as_deref() == Some("a");
    let copies = cluster.state.allocation["u1"].iter().find(on_a);

    let node = "a".to_owned();
    let uuid = "u1".to_owned();
    let deciders = Deciders::new(&cluster.state);
    let decided = deciders.decide(&uuid, 0, copies.expect("a primary"), &node, ask);

    let said = decided.iter().find(|decider| decider.name == "deployment");
    let said = said.map(|decider| (decider.yes, decider.explanation.as_str()));
    let reason = "cannot allocate primary shard to node with deployment state [DRAIN]";
    assert_eq!(said, refused.then_some((false, reason)));
}

#[rstest]
#[case::the_primary("c", true)]
#[case::a_replica("d", false)]
fn a_move_to_a_drained_node_is_refused_for_the_primary(#[case] from: &str, #[case] refused: bool) {
    let mut cluster = Cluster::start();
    cluster.metadata.drains = blue();
    cluster.state.metadata = cluster.metadata.clone();
    let copies = crate::state::Copies {
        primary: Some("c".to_owned()),
        replicas: vec!["d".to_owned()],
        ..Default::default()
    };

    let from = from.to_owned();
    let ask = Ask::Move { from: &from };
    let node = "a".to_owned();
    let decided = Deciders::new(&cluster.state).decide(&"u1".to_owned(), 0, &copies, &node, ask);

    let said = decided.iter().any(|decider| decider.name == "deployment");
    assert_eq!(said, refused);
}
