use rstest::rstest;

use super::check;
use crate::cluster_settings::Store;

#[rstest]
#[case::the_defaults(&[], None)]
#[case::equal(&[("cluster.minimum.index.refresh_interval", "1s")], None)]
#[case::never(
    &[("cluster.minimum.index.refresh_interval", "9s"), ("cluster.default.index.refresh_interval", "-1")],
    None
)]
#[case::longer(
    &[("cluster.minimum.index.refresh_interval", "6s")],
    Some("cluster minimum index refresh interval [6s] more than cluster default index refresh interval [1s]")
)]
#[case::shorter(
    &[("cluster.minimum.index.refresh_interval", "1ms"), ("cluster.default.index.refresh_interval", "0")],
    Some("cluster minimum index refresh interval [1ms] more than cluster default index refresh interval [0s]")
)]
#[case::as_many_shards(&[("cluster.routing.allocation.total_shards_limit", "1000")], None)]
#[case::fewer_shards(
    &[("cluster.routing.allocation.total_shards_limit", "999")],
    Some("MaxShardPerCluster 999 should be greater than or equal to MaxShardPerNode 1000")
)]
#[case::a_keep_alive(
    &[("search.max_keep_alive", "1m")],
    Some(
        "Default keep alive setting for request [search.default_keep_alive] should be smaller than max keep alive \
         [search.max_keep_alive], was (5m > 1m)"
    )
)]
fn settings_that_contradict_each_other_are_refused(
    #[case] given: &[(&str, &str)],
    #[case] refused: Option<&str>,
) {
    let defaults = Store::default();
    let value = |name: &str| {
        let given = given.iter().find(|(known, _)| *known == name);
        given.map_or_else(|| defaults.value(name), |(_, value)| (*value).to_owned())
    };
    let found = check(value).err();
    assert_eq!(
        found.as_ref().map(crate::error::OpenSearchError::reason),
        refused
    );
}
