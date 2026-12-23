use rstest::rstest;

use super::*;

fn node(roles: &[&str], size: Option<&str>) -> Node {
    let mut node = Node {
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        ..Node::default()
    };
    node.search.cache.size = size.map(str::to_owned);
    node
}

#[rstest]
#[case::no_warm_role(&["data"], None, true)]
#[case::warm_alone(&["warm"], None, true)]
#[case::warm_with_others(&["data", "warm"], None, false)]
#[case::a_size(&["data", "warm"], Some("10gb"), true)]
#[case::a_percentage(&["data", "warm"], Some("50%"), true)]
#[case::neither(&["warm"], Some("much"), false)]
#[case::neither_without_the_role(&["data"], Some("much"), false)]
fn a_warm_node_with_other_roles_needs_a_size(
    #[case] roles: &[&str],
    #[case] size: Option<&str>,
    #[case] runs: bool,
) {
    let refused = check(&node(roles, size));
    assert_eq!(refused.is_none(), runs, "{refused:?}");
    assert!(refused.is_none_or(|(key, _)| key == SETTING));
}

#[test]
fn the_size_is_a_share_of_the_disk_or_bytes() {
    let here = Path::new(".");
    let total = disk::usage(here).unwrap().total;
    assert_eq!(cache_size(&node(&["warm"], Some("3kb")), here), 3072);
    assert_eq!(cache_size(&node(&["warm"], Some("50%")), here), total / 2);
    assert_eq!(
        cache_size(&node(&["warm"], None), here),
        memory::share("80%", total).unwrap()
    );
}

#[test]
fn node_stats_show_the_cache_as_opensearch_does() {
    let shown = file_cache(CacheStats {
        size: 200,
        used: 50,
        hits: 3,
        misses: 2,
        evicted: 7,
    });
    assert_eq!(
        (&shown["total_in_bytes"], &shown["used_percent"]),
        (&json!(200), &json!(25))
    );
    let part = json!({
        "active_in_bytes": 0, "used_in_bytes": 50, "pinned_in_bytes": 0, "evictions_in_bytes": 7,
        "removed_in_bytes": 0, "active_percent": 0, "hit_count": 3, "miss_count": 2,
    });
    assert_eq!(shown["over_all_stats"], part);
    assert_eq!(shown["block_file_stats"], part);
    assert_eq!(shown["full_file_stats"]["hit_count"], 0);
    assert_eq!(shown["hit_count"], 3);
    assert_eq!(file_cache(CacheStats::default())["used_percent"], 0);
}
