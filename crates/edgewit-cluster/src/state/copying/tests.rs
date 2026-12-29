use std::collections::BTreeMap;

use rstest::rstest;

use super::{AT_ONCE, Limits, MOVING, SENT, TAKEN};
use crate::state::{ClusterState, Command, CopyOf, IndexShards, Member, filter::Filters};

const NODES: [&str; 5] = ["a", "b", "c", "d", "e"];

fn limits(settings: &[(&str, &str)]) -> Limits {
    let settings: BTreeMap<_, _> = settings.iter().copied().collect();
    Limits::from_settings(|name| settings.get(name).map(|text| (*text).to_owned()))
}

/// Marks every copy in sync, as [`super::super::allocation`] sees it next.
fn all_in_sync(state: &mut ClusterState) {
    let shards = state.allocation["u1"].clone();
    for (shard, copies) in (0..).zip(shards) {
        for node in copies.replicas {
            let copy = CopyOf {
                uuid: "u1".to_owned(),
                shard,
                node,
                term: copies.term,
            };
            state.apply(&Command::InSync(copy), state.version + 1);
        }
    }
}

/// Five nodes with ten shards and a replica of each, all in sync, that may no longer hold anything on `a`. One of the
/// nodes runs `version`.
fn emptied(settings: &[(&str, &str)], version: &str) -> ClusterState {
    let mut state = ClusterState::default();
    for id in NODES {
        let version = if id == "e" {
            version
        } else {
            env!("CARGO_PKG_VERSION")
        };
        let member = Member {
            id: id.to_owned(),
            name: id.to_owned(),
            roles: vec!["data".to_owned()],
            version: version.to_owned(),
            ..Member::default()
        };
        state.apply(&Command::Join(member), state.version + 1);
    }
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 10,
        replicas: 1,
        ..IndexShards::default()
    };
    let mut metadata = state.metadata.clone();
    metadata.indices = BTreeMap::from([("u1".to_owned(), index)]);
    state.apply(&Command::Metadata(metadata), state.version + 1);
    all_in_sync(&mut state);
    let mut metadata = state.metadata.clone();
    metadata.copying = limits(settings);
    metadata.filters = Filters::from_settings(
        "cluster.routing.allocation.",
        [("cluster.routing.allocation.exclude._name", "a")],
    );
    state.apply(&Command::Metadata(metadata), state.version + 1);
    state
}

/// How many copies each node takes, and how many it sends.
fn busy(state: &ClusterState) -> (BTreeMap<&str, usize>, BTreeMap<&str, usize>) {
    let (mut taken, mut sent) = (BTreeMap::new(), BTreeMap::new());
    for copies in &state.allocation["u1"] {
        for node in copies.behind() {
            *taken.entry(node.as_str()).or_default() += 1;
            let primary = copies.primary.as_deref().unwrap();
            *sent.entry(primary).or_default() += 1;
        }
    }
    (taken, sent)
}

fn held_by_a(state: &ClusterState) -> usize {
    let shards = state.allocation["u1"].iter();
    shards
        .filter(|copies| copies.holders().any(|node| node == "a"))
        .count()
}

#[rstest]
#[case::unset(&[], (2, 2, None))]
#[case::both(&[(AT_ONCE, "5")], (5, 5, None))]
#[case::one_apart(&[(AT_ONCE, "5"), (SENT, "1")], (5, 1, None))]
#[case::the_other_apart(&[(TAKEN, "7")], (7, 2, None))]
#[case::in_all(&[(MOVING, "3")], (2, 2, Some(3)))]
#[case::no_limit(&[(MOVING, "-1")], (2, 2, None))]
fn the_settings_say_how_many(
    #[case] settings: &[(&str, &str)],
    #[case] (taken, sent, moving): (usize, usize, Option<usize>),
) {
    let expected = Limits {
        taken,
        sent,
        moving,
    };
    assert_eq!(limits(settings), expected);
    assert_eq!(
        expected.is_default(),
        settings.is_empty() || (taken, sent, moving) == (2, 2, None)
    );
}

#[rstest]
#[case::by_default(&[], 4)]
#[case::one_a_node(&[(AT_ONCE, "1")], 2)]
#[case::two_in_all(&[(MOVING, "2")], 2)]
#[case::none(&[(MOVING, "0")], 0)]
#[case::none_taken(&[(TAKEN, "0")], 0)]
#[case::none_sent(&[(SENT, "0")], 0)]
fn a_node_is_emptied_by_several_copies_at_once(
    #[case] settings: &[(&str, &str)],
    #[case] expected: usize,
) {
    let state = emptied(settings, env!("CARGO_PKG_VERSION"));

    let limits = limits(settings);
    let (taken, sent) = busy(&state);
    assert!(
        taken.values().all(|copies| *copies <= limits.taken),
        "{taken:?}"
    );
    assert!(
        sent.values().all(|copies| *copies <= limits.sent),
        "{sent:?}"
    );
    assert_eq!(state.moving(), expected);
}

#[test]
fn others_follow_until_the_node_is_empty() {
    let mut state = emptied(&[], env!("CARGO_PKG_VERSION"));
    let before = held_by_a(&state);
    assert_eq!(before, 4);

    all_in_sync(&mut state);

    assert_eq!((held_by_a(&state), state.moving()), (0, 0));
    assert!(
        state.allocation["u1"]
            .iter()
            .all(|copies| copies.replicas.len() == 1)
    );
}

#[test]
fn one_copy_moves_at_a_time_while_an_older_node_is_there() {
    assert_eq!(emptied(&[], "33.0.0").moving(), 1);
}
