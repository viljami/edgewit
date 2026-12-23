use std::collections::BTreeMap;

use rstest::rstest;

use super::*;
use crate::state::{
    Command, Metadata,
    copies::Kind,
    disk::DiskUsage,
    explain::{Ask, Deciders},
    filter::Filters,
    restore::Restore,
};

const NOW: &str = env!("CARGO_PKG_VERSION");

fn member(id: &str, role: &str, version: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        roles: vec![role.to_owned()],
        version: version.to_owned(),
        ..Member::default()
    }
}

/// `logs`, of two shards with one replica and `wanted` search copies.
fn logs(copies: u32, only: bool) -> Metadata {
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 2,
        replicas: 1,
        search: Wanted { copies, only },
        ..IndexShards::default()
    };
    Metadata {
        indices: BTreeMap::from([("logs".to_owned(), index)]),
        ..Metadata::default()
    }
}

/// Data nodes `d1` and `d2` and search nodes `s1`, `s2` and `s3`, all of `version`, with [`logs`].
fn cluster(version: &str, copies: u32) -> ClusterState {
    let mut state = ClusterState::default();
    for (at, (id, role)) in (1..).zip([
        ("d1", "data"),
        ("d2", "data"),
        ("s1", "search"),
        ("s2", "search"),
        ("s3", "search"),
    ]) {
        state.apply(&Command::Join(member(id, role, version)), at);
    }
    state.apply(&Command::Metadata(logs(copies, false)), 6);
    state
}

fn live(state: &mut ClusterState, live: &[&str]) {
    let live = live.iter().map(|id| (*id).to_owned()).collect();
    state.apply(&Command::LiveAt { live, at: 1 }, 7);
}

/// Every search copy reports a commit.
fn start_all(state: &mut ClusterState) {
    for (shard, copies) in (0..).zip(state.allocation["logs"].clone()) {
        for node in copies.search.nodes {
            let copy = CopyOf {
                uuid: "logs".to_owned(),
                shard,
                node,
                term: 0,
            };
            state.apply(&Command::InSync(copy), 8);
        }
    }
}

fn nodes(state: &ClusterState, shard: usize) -> Vec<&str> {
    let search = &state.allocation["logs"][shard].search;
    search.nodes.iter().map(String::as_str).collect()
}

fn started(state: &ClusterState, shard: usize) -> Vec<&str> {
    let search = &state.allocation["logs"][shard].search;
    search.started.iter().map(String::as_str).collect()
}

#[rstest]
#[case::none(0, &[], &[])]
#[case::one(1, &["s1"], &["s2"])]
#[case::two(2, &["s1", "s2"], &["s3", "s1"])]
#[case::more_than_nodes(9, &["s1", "s2", "s3"], &["s1", "s2", "s3"])]
fn search_copies_spread_over_the_search_nodes(
    #[case] wanted: u32,
    #[case] first: &[&str],
    #[case] second: &[&str],
) {
    let state = cluster(NOW, wanted);
    assert_eq!(nodes(&state, 0), first);
    assert_eq!(nodes(&state, 1), second);
    // The others stay on the data nodes.
    for copies in &state.allocation["logs"] {
        let ordinary = copies.primary.iter().chain(&copies.replicas);
        assert!(ordinary.clone().all(|node| node.starts_with('d')));
        assert_eq!(ordinary.count(), 2);
    }
}

#[test]
fn an_older_node_knows_no_search_copies() {
    let state = cluster("7.10.0", 1);
    assert!(nodes(&state, 0).is_empty() && !state.has_search_copies());
    assert!(!state.is_holder(&state.members["s1"]));
}

#[test]
fn a_search_copy_answers_once_it_holds_a_commit() {
    let mut state = cluster(NOW, 1);
    assert!(matches!(
        state.search_copies("logs", 0)[..],
        [ShardState::Initializing(member)] if member.id == "s1"
    ));
    start_all(&mut state);
    assert!(matches!(
        state.search_copies("logs", 0)[..],
        [ShardState::Started(member)] if member.id == "s1"
    ));
    let held = state.search_copies_of("s1");
    assert_eq!(held, BTreeSet::from([("logs".to_owned(), 0)]));
    assert!(state.replicas_of("s1").is_empty() && state.shards_of("s1").is_empty());
}

#[test]
fn a_lost_nodes_search_copies_start_again_on_another() {
    let mut state = cluster(NOW, 1);
    start_all(&mut state);
    live(&mut state, &["d1", "d2", "s2", "s3"]);
    assert_eq!(nodes(&state, 0), ["s3"]);
    assert!(started(&state, 0).is_empty());
    assert_eq!(started(&state, 1), ["s2"]);
    live(&mut state, &["d1", "d2"]);
    assert!(nodes(&state, 0).is_empty() && nodes(&state, 1).is_empty());
}

#[test]
fn a_search_copy_never_takes_over() {
    let mut state = cluster(NOW, 1);
    start_all(&mut state);
    live(&mut state, &["s1", "s2"]);
    for copies in &state.allocation["logs"] {
        assert!(copies.primary.as_ref().unwrap().starts_with('d'));
    }
}

#[test]
fn fewer_copies_keep_those_that_answer() {
    let mut state = cluster(NOW, 2);
    let copy = CopyOf {
        uuid: "logs".to_owned(),
        shard: 0,
        node: "s2".to_owned(),
        term: 1,
    };
    state.apply(&Command::InSync(copy), 8);
    state.apply(&Command::Metadata(logs(1, false)), 9);
    assert_eq!(nodes(&state, 0), ["s2"]);
    assert_eq!(started(&state, 0), ["s2"]);
}

#[test]
fn a_filtered_node_keeps_its_copy_until_another_answers() {
    let mut state = cluster(NOW, 1);
    start_all(&mut state);
    let mut metadata = logs(1, false);
    metadata.filters = Filters::from_settings("", [("exclude._name", "s1")]);
    state.apply(&Command::Metadata(metadata), 9);
    assert_eq!(nodes(&state, 0), ["s3", "s1"]);
    assert_eq!(started(&state, 0), ["s1"]);
    start_all(&mut state);
    assert_eq!(nodes(&state, 0), ["s3"]);
}

#[test]
fn a_full_disk_gets_no_new_search_copy() {
    let mut state = cluster(NOW, 0);
    let usage = |node: &str, free| (node.to_owned(), DiskUsage { total: 100, free });
    let disks = [
        usage("d1", 90),
        usage("s1", 5),
        usage("s2", 90),
        usage("s3", 90),
    ];
    state.apply(&Command::Disk(BTreeMap::from(disks)), 7);
    state.apply(&Command::Metadata(logs(3, false)), 8);
    assert_eq!(nodes(&state, 0), ["s2", "s3"]);
}

#[test]
fn a_search_only_index_has_no_other_copies() {
    let mut state = cluster(NOW, 1);
    start_all(&mut state);
    let before = state.allocation["logs"][0].term;
    state.apply(&Command::Metadata(logs(1, true)), 9);
    state.apply(&Command::Tick(5), 10);
    for copies in &state.allocation["logs"] {
        assert!(copies.primary.is_none() && copies.replicas.is_empty());
        assert_eq!((copies.term, copies.search.started.len()), (before, 1));
    }
    // Its primary starts from the repositories.
    state.apply(&Command::Metadata(logs(1, false)), 11);
    for copies in &state.allocation["logs"] {
        assert!(copies.primary.is_some());
        assert_eq!(
            (copies.term, copies.restored),
            (before + 1, Some(before + 1))
        );
        assert_eq!((copies.replicas.len(), copies.search.started.len()), (1, 1));
    }
}

#[test]
fn a_restored_primary_keeps_the_search_copies() {
    let mut state = cluster(NOW, 1);
    start_all(&mut state);
    let restore = Restore {
        indices: vec!["logs".to_owned()],
        all: true,
    };
    state.apply(&Command::Restore(restore), 9);
    assert_eq!(started(&state, 0), ["s1"]);
}

#[test]
fn a_search_node_refuses_ordinary_copies() {
    let state = cluster(NOW, 0);
    let (index, node) = ("logs".to_owned(), "s1".to_owned());
    let deciders = Deciders::new(&state).decide(&index, 0, &Copies::default(), &node, Ask::Remain);
    let refused = deciders.iter().find(|decider| !decider.yes).unwrap();
    assert_eq!(refused.name, "search_replica_allocation");
    assert_eq!(
        refused.explanation,
        "node and shard are not compatible. node: [s1], is search node: [true]"
    );
}

/// Which deciders keep a search copy of the first shard off `node`.
fn refusals(state: &ClusterState, node: &str, ask: Ask<'_>) -> Vec<&'static str> {
    let copies = &state.allocation["logs"][0];
    Deciders::new(state)
        .decide(&"logs".to_owned(), 0, copies, &node.to_owned(), ask)
        .into_iter()
        .filter(|decider| !decider.yes)
        .map(|decider| decider.name)
        .collect()
}

#[test]
fn the_deciders_say_where_a_search_copy_may_go() {
    let mut state = cluster(NOW, 1);
    live(&mut state, &["d1", "d2", "s1", "s2", "s3"]);
    let held = nodes(&state, 0)[0].to_owned();
    let free = ["s1", "s2", "s3"].into_iter().find(|node| *node != held);
    let free = free.unwrap();
    assert_eq!(refusals(&state, free, Ask::Search), [""; 0]);
    assert_eq!(refusals(&state, &held, Ask::Search), ["same_shard"]);
    let data = refusals(&state, "d1", Ask::Search);
    assert!(data.contains(&"search_replica_allocation"), "{data:?}");
    assert_eq!(refusals(&state, &held, Ask::Remain), [""; 0]);
    let from = Ask::Move { from: &held };
    assert_eq!(refusals(&state, free, from), [""; 0]);
    let other = "d1".to_owned();
    let refused = refusals(&state, free, Ask::Move { from: &other });
    assert_eq!(refused, ["search_replica_allocation"]);
}

#[test]
fn a_shards_copies_are_listed_with_those_it_misses() {
    let listed = |state: &ClusterState| -> Vec<(Kind, bool, bool)> {
        let copies = state.listed("logs", 0).into_iter();
        copies
            .map(|copy| {
                let started = matches!(copy.state, ShardState::Started(_));
                (copy.kind, copy.allocated, started)
            })
            .collect()
    };
    let mut state = cluster(NOW, 4);
    live(&mut state, &["d1", "s1", "s2", "s3"]);
    let search = |started| (Kind::Search, true, started);
    let missing = (Kind::Search, false, false);
    let mut expected = vec![
        (Kind::Primary, true, true),
        (Kind::Replica, false, false),
        search(false),
        search(false),
        search(false),
        missing,
    ];
    assert_eq!(listed(&state), expected);

    start_all(&mut state);
    state.apply(&Command::Metadata(logs(4, true)), 9);
    expected = vec![search(true), search(true), search(true), missing];
    assert_eq!(listed(&state), expected);
}

#[rstest]
#[case::data("data", true)]
#[case::warm("warm", true)]
#[case::search("search", true)]
#[case::ingest("ingest", false)]
fn nodes_with_these_roles_hold_shards(#[case] role: &str, #[case] holds: bool) {
    assert_eq!(member("n", role, NOW).is_data(), holds);
}

/// Older nodes read a state without search copies as before, and a state with them loses none on the way.
#[test]
fn search_copies_are_sent_when_there_are_some() {
    for (copies, sent) in [(0, false), (1, true)] {
        let mut state = cluster(NOW, copies);
        live(&mut state, &["d1", "s1"]);
        start_all(&mut state);
        let index = serde_json::to_value(&state.metadata.indices["logs"]).unwrap();
        assert_eq!(index.get("search").is_some(), sent);
        let shard = &state.allocation["logs"][0];
        let json = serde_json::to_value(shard).unwrap();
        assert_eq!(json.get("search").is_some(), sent);
        assert_eq!(&serde_json::from_value::<Copies>(json).unwrap(), shard);
    }
}

#[test]
fn a_held_search_copy_says_whether_it_has_started() {
    let mut state = cluster(NOW, 1);
    live(&mut state, &["d1", "d2", "s1"]);
    let same_shard = |state: &ClusterState| {
        let (index, node) = ("logs".to_owned(), "s1".to_owned());
        let copies = &state.allocation["logs"][0];
        let deciders = Deciders::new(state).decide(&index, 0, copies, &node, Ask::Search);
        let decider = deciders.into_iter().find(|one| one.name == "same_shard");
        decider.unwrap().explanation
    };
    let waiting = same_shard(&state);
    assert!(waiting.contains("[S], s[INITIALIZING]"), "{waiting}");
    start_all(&mut state);
    let started = same_shard(&state);
    assert!(started.contains("[S], s[STARTED]"), "{started}");
}
