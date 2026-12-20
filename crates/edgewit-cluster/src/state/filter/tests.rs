use std::collections::BTreeMap;

use rstest::rstest;

use super::{Filters, glob};
use crate::state::Member;

fn node() -> Member {
    Member {
        id: "Xk1".to_owned(),
        name: "n1".to_owned(),
        transport: "10.0.0.7:9300".to_owned(),
        attributes: BTreeMap::from([
            ("zone".to_owned(), "eu-1a".to_owned()),
            ("temp".to_owned(), "hot".to_owned()),
        ]),
        ..Member::default()
    }
}

fn filters(settings: &[(&str, &str)]) -> Filters {
    Filters::from_settings(
        "cluster.routing.allocation.",
        settings.iter().map(|(key, value)| (*key, *value)),
    )
}

#[rstest]
#[case::none(&[], true)]
#[case::excluded_by_name(&[("cluster.routing.allocation.exclude._name", "n1")], false)]
#[case::excluded_by_one_of_names(&[("cluster.routing.allocation.exclude._name", "n2, n1")], false)]
#[case::other_name_excluded(&[("cluster.routing.allocation.exclude._name", "n2")], true)]
#[case::excluded_by_wildcard(&[("cluster.routing.allocation.exclude._name", "n*")], false)]
#[case::excluded_by_ip(&[("cluster.routing.allocation.exclude._ip", "10.0.0.*")], false)]
#[case::excluded_by_id(&[("cluster.routing.allocation.exclude._id", "Xk1")], false)]
#[case::excluded_by_attribute(&[("cluster.routing.allocation.exclude.zone", "eu-1a")], false)]
#[case::exclude_of_a_missing_attribute(&[("cluster.routing.allocation.exclude.rack", "r1")], true)]
#[case::included(&[("cluster.routing.allocation.include.zone", "eu-1b,eu-1a")], true)]
#[case::not_included(&[("cluster.routing.allocation.include.zone", "eu-1b")], false)]
#[case::included_by_any_attribute(
    &[("cluster.routing.allocation.include.zone", "us-*"), ("cluster.routing.allocation.include.temp", "hot")],
    true
)]
#[case::required(&[("cluster.routing.allocation.require.temp", "hot")], true)]
#[case::required_missing(&[("cluster.routing.allocation.require.rack", "r1")], false)]
#[case::required_all_of(
    &[("cluster.routing.allocation.require.temp", "hot"), ("cluster.routing.allocation.require.zone", "us-1a")],
    false
)]
#[case::empty_value_sets_nothing(&[("cluster.routing.allocation.exclude._name", "")], true)]
#[case::other_prefix_ignored(&[("index.routing.allocation.exclude._name", "n1")], true)]
fn a_node_passes_the_filters_as_opensearch_matches_them(
    #[case] settings: &[(&str, &str)],
    #[case] passes: bool,
) {
    assert_eq!(filters(settings).allows(&node()), passes);
}

#[rstest]
#[case::exact("abc", "abc", true)]
#[case::prefix("ab*", "abc", true)]
#[case::suffix("*bc", "abc", true)]
#[case::middle("a*c", "abc", true)]
#[case::several("a*b*d", "axbxcd", true)]
#[case::too_short("ab*bc", "abc", false)]
#[case::other("x*", "abc", false)]
fn wildcards_match_any_run_of_characters(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] matched: bool,
) {
    assert_eq!(glob(pattern, text), matched);
}
