//! What an index says for itself comes before the cluster's settings (ADR 0308).

use super::*;

const NEW: &str = "99.0.0";

fn index(allocation: Option<&str>, rebalance: Option<&str>) -> OfIndex {
    OfIndex::from_settings(allocation, rebalance)
}

#[test]
fn the_settings_of_an_index_are_read_in_any_case() {
    let read = |text| index(Some(text), Some(text));
    let of = |allocation, rebalance| OfIndex {
        allocation: Some(allocation),
        rebalance: Some(rebalance),
    };
    assert_eq!(read("NONE"), of(Allocation::None, Rebalance::None));
    assert_eq!(
        read("primaries"),
        of(Allocation::Primaries, Rebalance::Primaries)
    );
    assert_eq!(read("all"), of(Allocation::All, Rebalance::All));
    assert!(index(None, None).is_unset());
    assert!(!read("all").is_unset());
}

#[rstest]
#[case::forbidden(Allocation::All, Some("none"), 0, 0)]
#[case::no_replicas(Allocation::All, Some("new_primaries"), 2, 0)]
#[case::allowed_again(Allocation::None, Some("all"), 2, 2)]
#[case::as_the_cluster(Allocation::Primaries, None, 2, 0)]
fn an_index_decides_which_of_its_copies_are_placed(
    #[case] cluster: Allocation,
    #[case] of_index: Option<&str>,
    #[case] primaries: usize,
    #[case] replicas: usize,
) {
    let mut log = Log::of(&["a", "b"], NEW);
    log.publish_with(allocation(cluster), index(of_index, None), 2, 1);
    assert_eq!((log.primaries(), log.replicas()), (primaries, replicas));
}

#[rstest]
#[case::kept(Rebalance::All, None, Some("none"), false)]
#[case::moved(Rebalance::None, None, Some("all"), true)]
#[case::not_placed_anew(Rebalance::All, Some("new_primaries"), None, false)]
fn an_index_decides_whether_its_copies_move(
    #[case] cluster: Rebalance,
    #[case] allocation: Option<&str>,
    #[case] of_index: Option<&str>,
    #[case] moves: bool,
) {
    let mut log = Log::of(&["a", "b"], NEW);
    log.publish_with(rebalance(cluster), index(allocation, of_index), 6, 0);
    log.settle();
    log.apply(&Command::Join(member("c", NEW)));
    log.settle();
    assert_eq!(log.copies_on("c") > 0, moves);
}

/// Copies that may not stay on their node go only where the index lets them.
#[rstest]
#[case::allowed(None, true)]
#[case::forbidden(Some("none"), false)]
#[case::only_primaries(Some("primaries"), true)]
fn a_copy_that_may_not_stay_moves_only_if_its_index_allows_it(
    #[case] of_index: Option<&str>,
    #[case] moves: bool,
) {
    let mut log = Log::of(&["a", "b"], NEW);
    log.publish(Enable::default(), 1, 0);
    let from = log.state.allocation["u1"][0].primary.clone().unwrap();
    let mut metadata = log.state.metadata.clone();
    let shards = metadata.indices.get_mut("u1").unwrap();
    shards.enable = index(of_index, None);
    shards.filters =
        crate::state::filter::Filters::from_settings("", [("exclude._name", from.as_str())]);
    log.apply(&Command::Metadata(metadata));
    log.settle();
    let now = log.state.allocation["u1"][0].primary.clone().unwrap();
    assert_eq!(now != from, moves);
}

/// As with the cluster's setting: no other node could take it. The time is up once the delay has passed in full.
#[rstest]
#[case::none_may_be_placed(Some("primaries"), true)]
#[case::another_takes_it(None, false)]
fn a_replica_waits_for_its_node_while_its_index_places_none(
    #[case] of_index: Option<&str>,
    #[case] waits: bool,
) {
    let mut log = Log::of(&["a", "b", "c"], NEW);
    log.publish(Enable::default(), 1, 1);
    log.settle();
    let copies = log.state.allocation["u1"][0].clone();
    log.publish_with(Enable::default(), index(of_index, None), 1, 1);
    let left = &copies.replicas[0];
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|node| node != left)
        .collect();
    log.live(&others, 1);
    log.apply(&Command::Tick(1 + DELAY));
    assert_eq!(log.state.waits_for("u1", left), waits);
    assert_eq!(
        log.state.allocation["u1"][0].replicas == copies.replicas,
        waits
    );
}

#[test]
fn an_older_member_keeps_every_node_to_the_settings_of_the_cluster() {
    let mut log = Log::of(&["a", "b"], NEW);
    log.apply(&Command::Join(member("c", "23.0.0")));
    log.publish_with(Enable::default(), index(Some("none"), None), 2, 1);
    assert_eq!((log.primaries(), log.replicas()), (2, 2));
}

#[rstest]
#[case::the_index(
    Some("primaries"),
    "replica allocations are forbidden due to index setting [index.routing.allocation.enable=primaries]"
)]
#[case::the_cluster(
    None,
    "no allocations are allowed due to cluster setting [cluster.routing.allocation.enable=none]"
)]
#[case::the_index_allows(Some("all"), "all allocations are allowed")]
fn allocation_explain_names_the_setting(#[case] of_index: Option<&str>, #[case] text: &str) {
    let enable = allocation(Allocation::None).with(index(of_index, Some("none")));
    assert_eq!(enable.explain(super::super::Copy::Replica), text);
}
