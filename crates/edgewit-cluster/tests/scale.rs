//! The cluster state at scale (ADR 0063): a simulated cluster of 100 data nodes holding 10,000 shards stays
//! responsive. Every node applies each command and reallocates, so each command must stay cheap at this size, and a
//! metadata change must publish only what changed.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use edgewit_cluster::{
    ClusterState, Command, Member, Metadata,
    state::{IndexShards, diff::MetadataDiff},
};
use rstest::rstest;
use serde_json::json;

const NODES: u64 = 100;
const INDICES: usize = 2000;
const SHARDS: u32 = 5;

/// How long a node may take to apply one command at this size, in a debug build on a CI runner: an order of
/// magnitude above what it takes, so only a change in complexity fails it.
const BUDGET: Duration = Duration::from_secs(2);

/// A release whose nodes even out only the totals, and one whose nodes weigh each index's copies too (ADR 0141).
const BY_TOTAL: &str = "3.23.0";
const BY_INDEX: &str = "99.0.0";

fn member(id: &str, raft_id: u64, version: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: format!("node-{id}"),
        raft_id,
        roles: vec!["data".to_owned()],
        version: version.to_owned(),
        ..Member::default()
    }
}

fn index(name: &str) -> IndexShards {
    IndexShards {
        name: name.to_owned(),
        shards: SHARDS,
        replicas: 0,
        delayed_ms: 0,
        ..IndexShards::default()
    }
}

/// A catalog file with an entry for each of `names`, shaped as an index's settings and mappings are.
fn catalog(names: &[String]) -> String {
    let indices: serde_json::Map<String, serde_json::Value> = names
        .iter()
        .map(|name| {
            let entry = json!({
                "uuid": format!("uuid-{name}"),
                "settings": {"number_of_shards": SHARDS, "number_of_replicas": 0},
                "mappings": {"properties": {
                    "@timestamp": {"type": "date"},
                    "message": {"type": "text"},
                    "host": {"type": "keyword"},
                }},
            });
            (name.clone(), entry)
        })
        .collect();
    json!({ "indices": indices }).to_string()
}

fn metadata(count: usize) -> Metadata {
    let names: Vec<String> = (0..count).map(|i| format!("logs-{i:05}")).collect();
    Metadata {
        files: BTreeMap::from([("catalog.json".to_owned(), catalog(&names))]),
        indices: names
            .iter()
            .map(|name| (format!("uuid-{name}"), index(name)))
            .collect(),
        ..Metadata::default()
    }
}

/// Applies `command` as the log entry after the state's, within the budget.
fn timed(state: &mut ClusterState, command: &Command) {
    let started = Instant::now();
    state.apply(command, state.version + 1);
    let took = started.elapsed();
    assert!(took < BUDGET, "{command} took {took:?}");
}

/// The number of shard copies on each live data node.
fn load(state: &ClusterState) -> BTreeMap<String, usize> {
    let mut load: BTreeMap<String, usize> =
        state.live.iter().map(|node| (node.clone(), 0)).collect();
    for node in state
        .allocation
        .values()
        .flatten()
        .filter_map(|copies| copies.primary.as_ref())
    {
        if let Some(count) = load.get_mut(node) {
            *count += 1;
        }
    }
    load
}

/// 100 data nodes of `version`, then 2,000 indices of five shards.
fn big_cluster(version: &str) -> ClusterState {
    let mut state = ClusterState::default();
    for raft_id in 1..=NODES {
        timed(
            &mut state,
            &Command::Join(member(&format!("n{raft_id:03}"), raft_id, version)),
        );
    }
    timed(&mut state, &Command::Metadata(metadata(INDICES)));
    state
}

#[rstest]
#[case::by_total(BY_TOTAL)]
#[case::by_index(BY_INDEX)]
fn ten_thousand_shards_spread_evenly_over_a_hundred_nodes(#[case] version: &str) {
    let state = big_cluster(version);
    let load = load(&state);
    assert_eq!(load.len(), 100);
    assert_eq!(load.values().sum::<usize>(), 10_000);
    assert!(load.values().all(|count| *count == 100), "{load:?}");
}

#[rstest]
#[case::by_total(BY_TOTAL)]
#[case::by_index(BY_INDEX)]
fn nodes_joining_leaving_and_the_clock_apply_within_budget(#[case] version: &str) {
    let mut state = big_cluster(version);
    timed(
        &mut state,
        &Command::Join(member("late", NODES + 1, version)),
    );
    let live: BTreeSet<String> = state
        .members
        .keys()
        .filter(|node| *node != "n001")
        .cloned()
        .collect();
    timed(&mut state, &Command::LiveAt { live, at: 1000 });
    timed(&mut state, &Command::Tick(2000));
    // Without replicas, the shards of the node that left wait for it: their data is only there.
    let load = load(&state);
    assert!(!load.contains_key("n001"));
    assert!(load.contains_key("late"));
    assert_eq!(load.values().sum::<usize>(), 9_900);
}

#[rstest]
#[case::by_total(BY_TOTAL)]
#[case::by_index(BY_INDEX)]
fn a_new_index_publishes_a_diff_of_its_own_size(#[case] version: &str) {
    let mut state = big_cluster(version);
    let whole = metadata(INDICES + 1);
    let diff = MetadataDiff::between(&state.metadata, &whole);
    let whole_size = serde_json::to_vec(&Command::Metadata(whole.clone()))
        .unwrap()
        .len();
    let diff_command = Command::MetadataDiff(diff);
    let diff_size = serde_json::to_vec(&diff_command).unwrap().len();
    assert!(
        diff_size < 1024,
        "one index's diff is {diff_size} bytes, the whole metadata {whole_size}"
    );
    assert!(whole_size > 100 * diff_size);
    timed(&mut state, &diff_command);
    assert_eq!(state.metadata.indices, whole.indices);
    assert!(MetadataDiff::between(&state.metadata, &whole).is_empty());
}
