use std::collections::BTreeMap;

use edgewit_cluster::{
    Command, Member, Metadata,
    state::{IndexShards, tier::Tier},
};
use rstest::rstest;

use super::*;

/// The state of a node `w`, hot and warm, that holds `logs`, which the cluster knows to go to `tier`.
fn state(tier: Option<Tier>) -> ClusterState {
    let mut state = ClusterState::default();
    let member = Member {
        id: "w".to_owned(),
        roles: ["data", "warm"].map(str::to_owned).into(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        ..Member::default()
    };
    state.apply(&Command::Join(member), 1);
    let index = IndexShards {
        shards: 1,
        tier,
        ..IndexShards::default()
    };
    let metadata = Metadata {
        indices: BTreeMap::from([("id".to_owned(), index)]),
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 2);
    state
}

fn logs() -> IndexMeta {
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.uuid = "id".to_owned();
    meta
}

#[test]
fn an_index_arrives_once_nothing_is_left_to_move() {
    let mut meta = logs();
    meta.settings.start_moving(true, 7);
    let mut there = state(Some(Tier::Warm));
    assert_eq!(arrived(vec![meta.clone()], &there), ["logs"]);
    let live = std::iter::empty().collect();
    there.apply(&Command::LiveAt { live, at: 1 }, 9);
    assert_eq!(arrived(vec![meta], &there), Vec::<String>::new());
}

/// Its copies are still those of before the move.
#[rstest]
#[case::first(None)]
#[case::back(Some(Tier::Hot))]
fn an_index_whose_move_the_cluster_does_not_know_yet_has_not_arrived(#[case] known: Option<Tier>) {
    let mut meta = logs();
    meta.settings.start_moving(true, 7);
    assert_eq!(arrived(vec![meta], &state(known)), Vec::<String>::new());
}

#[test]
fn an_index_that_stays_does_not_arrive() {
    let mut meta = logs();
    assert_eq!(
        arrived(vec![meta.clone()], &state(None)),
        Vec::<String>::new()
    );
    meta.settings.start_moving(true, 7);
    meta.settings.arrive();
    assert_eq!(
        arrived(vec![meta], &state(Some(Tier::Warm))),
        Vec::<String>::new()
    );
}
