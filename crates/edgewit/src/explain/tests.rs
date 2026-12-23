use std::collections::{BTreeMap, BTreeSet};

use edgewit_cluster::{
    ClusterState,
    state::{Copies, IndexShards, Kind},
};
use rstest::rstest;

use super::{Request, Target, find, first_unassigned};

#[rstest]
#[case::any(
    Request::default(),
    "ClusterAllocationExplainRequest[useAnyUnassignedShard=true,includeYesDecisions?=false"
)]
#[case::named(
    Request { index: Some("logs".to_owned()), shard: Some(1), primary: Some(true), current_node: Some("n1".to_owned()), include_yes: true },
    "ClusterAllocationExplainRequest[index=logs,shard=1,primary?=true,currentNode=n1,includeYesDecisions?=true"
)]
#[case::partly_named(
    Request { index: Some("logs".to_owned()), ..Request::default() },
    "ClusterAllocationExplainRequest[index=logs,shard=null,primary?=null,includeYesDecisions?=false"
)]
fn requests_print_as_opensearch_prints_them(#[case] request: Request, #[case] shown: &str) {
    assert_eq!(request.shown(), shown);
}

/// Index `logs` of one shard and two replicas: the primary on `a`, a replica in sync on `b`, one on `c` (gone).
fn state() -> ClusterState {
    let mut state = ClusterState {
        live: BTreeSet::from(["a".to_owned(), "b".to_owned()]),
        ..ClusterState::default()
    };
    state.metadata.indices.insert(
        "u1".to_owned(),
        IndexShards {
            name: "logs".to_owned(),
            shards: 1,
            replicas: 2,
            ..IndexShards::default()
        },
    );
    state.allocation = BTreeMap::from([(
        "u1".to_owned(),
        vec![Copies {
            primary: Some("a".to_owned()),
            term: 1,
            replicas: vec!["b".to_owned(), "c".to_owned()],
            in_sync: BTreeSet::from(["b".to_owned()]),
            ..Copies::default()
        }],
    )]);
    state
}

fn target(primary: bool, node: Option<&str>) -> Target {
    Target {
        uuid: "u1".to_owned(),
        shard: 0,
        kind: if primary {
            Kind::Primary
        } else {
            Kind::Replica
        },
        node: node.map(str::to_owned),
    }
}

#[test]
fn the_first_unassigned_copy_is_a_replica_waiting_for_its_node() {
    assert_eq!(first_unassigned(&state()), Some(target(false, Some("c"))));
}

#[test]
fn a_replica_asked_for_is_an_unassigned_one_first() {
    let request = Request {
        index: Some("logs".to_owned()),
        shard: Some(0),
        primary: Some(false),
        ..Request::default()
    };
    assert_eq!(find(&state(), &request).unwrap(), target(false, Some("c")));
}
