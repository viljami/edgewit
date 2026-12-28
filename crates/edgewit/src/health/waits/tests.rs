use rstest::rstest;

use super::{Health, Status, Waits};
use crate::params::pairs;

/// Three nodes, five active copies, two that start, one that moves and one without a node.
const BUSY: Health = Health {
    status: Status::Yellow,
    nodes: 3,
    data_nodes: 3,
    primaries: 4,
    active: 5,
    initializing: 2,
    relocating: 1,
    unassigned: 1,
    delayed: 0,
};

fn waits(query: &str) -> Result<Waits, (u16, String)> {
    let query = query.replace('<', "%3C").replace('>', "%3E");
    let uri = format!("/_cluster/health?{query}").parse().unwrap();
    Waits::parse(&pairs(&uri)).map_err(|error| (error.status().as_u16(), error.reason().to_owned()))
}

#[rstest]
#[case::nothing("", true)]
#[case::its_status("wait_for_status=yellow", true)]
#[case::a_better_status("wait_for_status=green", false)]
#[case::its_nodes("wait_for_nodes=3", true)]
#[case::other_nodes("wait_for_nodes=4", false)]
#[case::no_word_on_nodes("wait_for_nodes=", true)]
#[case::at_least("wait_for_nodes=>=3", true)]
#[case::at_least_more("wait_for_nodes=>=4", false)]
#[case::at_least_less("wait_for_nodes=ge(2)", true)]
#[case::at_most("wait_for_nodes=<=3", true)]
#[case::at_most_less("wait_for_nodes=le(2)", false)]
#[case::at_most_more("wait_for_nodes=le(4)", true)]
#[case::more_than("wait_for_nodes=>2", true)]
#[case::more_than_its_own("wait_for_nodes=gt(3)", false)]
#[case::fewer_than("wait_for_nodes=<4", true)]
#[case::fewer_than_its_own("wait_for_nodes=lt(3)", false)]
#[case::copies("wait_for_active_shards=5", true)]
#[case::more_copies("wait_for_active_shards=6", false)]
#[case::no_copies("wait_for_active_shards=0", true)]
#[case::every_copy("wait_for_active_shards=all", false)]
#[case::moving("wait_for_no_relocating_shards", false)]
#[case::moving_may("wait_for_no_relocating_shards=false", true)]
#[case::starting("wait_for_no_initializing_shards", false)]
#[case::starting_may("wait_for_no_initializing_shards=false", true)]
#[case::changes("wait_for_events=languid", true)]
#[case::one_of_two("wait_for_nodes=3&wait_for_active_shards=6", false)]
fn a_busy_cluster_meets(#[case] query: &str, #[case] met: bool) {
    assert_eq!(waits(query).unwrap().met(&BUSY), met);
}

#[rstest]
#[case::one_starts(1, 0, false)]
#[case::one_has_no_node(0, 1, false)]
#[case::none(0, 0, true)]
fn every_copy_is_active(#[case] initializing: u64, #[case] unassigned: u64, #[case] met: bool) {
    let health = Health {
        initializing,
        unassigned,
        ..BUSY
    };

    assert_eq!(
        waits("wait_for_active_shards=all").unwrap().met(&health),
        met
    );
}

#[rstest]
#[case::status(
    "wait_for_status=blue",
    "No enum constant org.opensearch.cluster.health.ClusterHealthStatus.BLUE"
)]
#[case::events(
    "wait_for_events=x",
    "No enum constant org.opensearch.common.Priority.X"
)]
#[case::nodes("wait_for_nodes=le(x)", "For input string: \"x\"")]
#[case::copies("wait_for_active_shards=ALL", "cannot parse ActiveShardCount[ALL]")]
#[case::negative("wait_for_active_shards=-1", "shard count cannot be a negative value")]
#[case::moving(
    "wait_for_no_relocating_shards=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::starting(
    "wait_for_no_initializing_shards=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
fn what_is_no_condition_is_refused(#[case] query: &str, #[case] reason: &str) {
    assert_eq!(waits(query), Err((400, reason.to_owned())));
}
