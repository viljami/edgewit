use std::collections::BTreeMap;

use rstest::rstest;

use super::{Ask, Deciders};
use crate::state::{
    ClusterState, Command, Copies, IndexShards, Member, Metadata, awareness::Awareness,
    disk::DiskUsage, filter::Filters, limit::PerNode,
};

fn member(id: &str, zone: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        roles: vec!["data".to_owned()],
        version: "3.20.0".to_owned(),
        attributes: BTreeMap::from([("zone".to_owned(), zone.to_owned())]),
        ..Member::default()
    }
}

/// Nodes `a` (zone z1) and `b` (zone z2), index `u1` (`logs`) of one shard and one replica, with `metadata` changes.
fn state(change: impl FnOnce(&mut Metadata)) -> ClusterState {
    let mut state = ClusterState::default();
    state.apply(&Command::Join(member("a", "z1")), 1);
    state.apply(&Command::Join(member("b", "z2")), 2);
    let mut metadata = Metadata {
        indices: BTreeMap::from([(
            "u1".to_owned(),
            IndexShards {
                name: "logs".to_owned(),
                shards: 1,
                replicas: 1,
                ..IndexShards::default()
            },
        )]),
        ..Metadata::default()
    };
    change(&mut metadata);
    state.metadata = metadata;
    state
}

fn primary_on_a() -> Copies {
    Copies {
        primary: Some("a".to_owned()),
        term: 1,
        ..Copies::default()
    }
}

/// The deciders that say no to a replica of `u1` on `node`, by name and reason.
fn refusals(state: &ClusterState, copies: &Copies, node: &str) -> Vec<(&'static str, String)> {
    Deciders::new(state)
        .decide(
            &"u1".to_owned(),
            0,
            copies,
            &node.to_owned(),
            Ask::Allocate { primary: false },
        )
        .into_iter()
        .filter(|decider| !decider.yes)
        .map(|decider| (decider.name, decider.explanation))
        .collect()
}

#[test]
fn a_node_holding_the_primary_refuses_its_replica() {
    let state = state(|_| {});
    assert_eq!(
        refusals(&state, &primary_on_a(), "a"),
        [(
            "same_shard",
            "a copy of this shard is already allocated to this node [[logs][0], node[a], [P], s[STARTED]]"
                .to_owned()
        )]
    );
    assert!(refusals(&state, &primary_on_a(), "b").is_empty());
}

#[rstest]
#[case::by_address("10.0.0.1", "address")]
#[case::by_name("rack-7", "name")]
fn another_node_of_the_host_refuses_when_told(#[case] host: &str, #[case] kind: &str) {
    let mut state = state(|metadata| metadata.balancing.by_host = true);
    for (port, member) in (9300..).zip(state.members.values_mut()) {
        member.version = "99.0.0".to_owned();
        member.transport = format!("{host}:{port}");
    }
    let why = format!(
        "a copy of this shard is already allocated to host {kind} [{host}], on node [a], and \
         [cluster.routing.allocation.same_shard.host] is [true] which forbids more than one node on this host from \
         holding a copy of this shard"
    );
    assert_eq!(
        refusals(&state, &primary_on_a(), "b"),
        [("same_shard", why)]
    );
}

#[test]
fn a_replica_waits_for_its_primary() {
    let state = state(|_| {});
    let refused = refusals(&state, &Copies::default(), "b");
    assert_eq!(refused[0].0, "replica_after_primary_active");
}

#[rstest]
#[case::cluster_exclude(
    "cluster.routing.allocation.",
    "cluster.routing.allocation.exclude._name",
    "node matches cluster setting [cluster.routing.allocation.exclude] filters [_name:\"b\"]"
)]
#[case::index_require(
    "index.routing.allocation.",
    "index.routing.allocation.require.zone",
    "node does not match index setting [index.routing.allocation.require] filters [zone:\"z1\"]"
)]
fn filters_say_which_setting_refuses(
    #[case] prefix: &str,
    #[case] key: &str,
    #[case] expected: &str,
) {
    let value = if key.ends_with("_name") { "b" } else { "z1" };
    let filters = Filters::from_settings(prefix, [(key, value)]);
    let state = state(|metadata| {
        if prefix.starts_with("index") {
            metadata.indices.get_mut("u1").unwrap().filters = filters;
        } else {
            metadata.filters = filters;
        }
    });
    assert_eq!(
        refusals(&state, &primary_on_a(), "b"),
        [("filter", expected.to_owned())]
    );
}

#[test]
fn a_node_past_the_low_watermark_refuses_a_replica_but_takes_a_primary() {
    let mut state = state(|_| {});
    state.disk = BTreeMap::from([(
        "b".to_owned(),
        DiskUsage {
            total: 1000,
            free: 120,
        },
    )]);
    assert_eq!(
        refusals(&state, &primary_on_a(), "b"),
        [(
            "disk_threshold",
            "the node is above the low watermark cluster setting [cluster.routing.allocation.disk.watermark.low=85%], \
             using more disk space than the maximum allowed [85.0%], actual free: [12.0%]"
                .to_owned()
        )]
    );
    let primary = Deciders::new(&state).decide(
        &"u1".to_owned(),
        0,
        &Copies::default(),
        &"b".to_owned(),
        Ask::Allocate { primary: true },
    );
    assert!(primary.iter().all(|decider| decider.yes), "{primary:?}");
}

#[test]
fn awareness_says_why_a_zone_is_full() {
    let mut state = state(|metadata| {
        metadata.awareness = Awareness::from_settings([
            ("cluster.routing.allocation.awareness.attributes", "zone"),
            (
                "cluster.routing.allocation.awareness.force.zone.values",
                "z1,z2,z3",
            ),
        ]);
        metadata.indices.get_mut("u1").unwrap().replicas = 0;
    });
    state.apply(&Command::Join(member("c", "z1")), 3);
    let copies = Copies {
        replicas: vec!["b".to_owned()],
        ..primary_on_a()
    };
    let remain =
        Deciders::new(&state).decide(&"u1".to_owned(), 0, &copies, &"b".to_owned(), Ask::Remain);
    let awareness = remain
        .iter()
        .find(|decider| decider.name == "awareness")
        .unwrap();
    assert!(awareness.yes, "{awareness:?}");
    let refused = refusals(&state, &primary_on_a(), "c");
    assert_eq!(refused.len(), 1);
    assert!(
        refused[0].1.starts_with(
            "there are too many copies of the shard allocated to nodes with attribute [zone]"
        ),
        "{refused:?}"
    );
}

#[rstest]
#[case::cluster(
    (1, -1),
    "too many shards [1] allocated to this node, cluster setting \
     [cluster.routing.allocation.total_shards_per_node=1]"
)]
#[case::index(
    (3, 1),
    "too many shards [1] allocated to this node for index [logs], index setting \
     [index.routing.allocation.total_shards_per_node=1]"
)]
fn a_node_at_its_limit_says_which(#[case] (cluster, index): (i32, i32), #[case] reason: &str) {
    let mut state = state(|metadata| {
        metadata.per_node = PerNode(cluster);
        metadata.indices.get_mut("u1").unwrap().per_node = PerNode(index);
    });
    for member in state.members.values_mut() {
        "99.0.0".clone_into(&mut member.version);
    }
    let copies = vec![primary_on_a(), Copies::default()];
    state.allocation = BTreeMap::from([("u1".to_owned(), copies)]);

    let on = |node: &str, ask: Ask<'_>| {
        let (uuid, node) = ("u1".to_owned(), node.to_owned());
        let deciders = Deciders::new(&state);
        let decided = deciders.decide(&uuid, 1, &Copies::default(), &node, ask);
        let limit = decided.into_iter().find(|one| one.name == "shards_limit");
        limit.map(|limit| (limit.yes, limit.explanation)).unwrap()
    };

    let allocate = || Ask::Allocate { primary: true };
    assert_eq!(on("a", allocate()), (false, reason.to_owned()));
    assert!(on("a", Ask::Remain).0, "at the limit, not past it");
    let within = format!(
        "the shard count [0] for this node is under the index limit [{index}], index primary limit [-1], cluster \
         level node limit [{cluster}] and cluster level primary node limit [-1]"
    );
    assert_eq!(on("b", allocate()), (true, within));
}

#[test]
fn without_limits_the_decider_says_they_are_off() {
    let state = state(|_| {});
    let decided = Deciders::new(&state).decide(
        &"u1".to_owned(),
        0,
        &primary_on_a(),
        &"a".to_owned(),
        Ask::Remain,
    );
    let limit = decided.iter().find(|one| one.name == "shards_limit");
    assert_eq!(
        limit.unwrap().explanation,
        "total shard limits are disabled: [index: -1, index primary: -1, cluster: -1, cluster primary: -1] <= 0"
    );
}
