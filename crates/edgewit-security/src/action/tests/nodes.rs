//! What is asked of the nodes of a cluster, and pages of its indices and shards.

use rstest::rstest;

use super::{Access, classify, cluster, index};

#[rstest]
#[case::nodes("GET", "/_nodes", "monitor/nodes/info")]
#[case::info("GET", "/_nodes/n1/info/http", "monitor/nodes/info")]
#[case::stats("GET", "/_nodes/n1/stats/os", "monitor/nodes/stats")]
#[case::usage("GET", "/_nodes/usage", "monitor/nodes/usage")]
#[case::usage_of_nodes("GET", "/_nodes/n1/usage/rest_actions", "monitor/nodes/usage")]
#[case::hot_threads("GET", "/_nodes/hot_threads", "monitor/nodes/hot_threads")]
#[case::hot_threads_of_nodes("GET", "/_nodes/n1/hot_threads", "monitor/nodes/hot_threads")]
#[case::older_path("GET", "/_cluster/nodes/hot_threads", "monitor/nodes/hot_threads")]
#[case::older_path_of_nodes("GET", "/_cluster/nodes/n1/hot_threads", "monitor/nodes/hot_threads")]
#[case::reload(
    "POST",
    "/_nodes/reload_secure_settings",
    "admin/nodes/reload_secure_settings"
)]
#[case::reload_nodes(
    "POST",
    "/_nodes/n1/reload_secure_settings",
    "admin/nodes/reload_secure_settings"
)]
fn a_request_to_nodes_has_an_action(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &str,
) {
    let Access::Check(required) = classify(method, path) else {
        panic!("{path}");
    };
    assert_eq!(required.cluster, [format!("cluster:{action}")]);
}

#[rstest]
#[case::indices("/_list/indices", "/_cat/indices")]
#[case::some_indices("/_list/indices/logs", "/_cat/indices/logs")]
#[case::shards("/_list/shards", "/_cat/shards")]
#[case::some_shards("/_list/shards/logs", "/_cat/shards/logs")]
#[case::paths("/_list", "/_cat")]
fn a_page_needs_what_the_whole_table_needs(#[case] page: &str, #[case] table: &str) {
    assert_eq!(classify("GET", page), classify("GET", table));
}

#[rstest]
#[case::nothing("/_plugins/_refresh_search_analyzers", cluster(&[]))]
#[case::an_index(
    "/_plugins/_refresh_search_analyzers/logs",
    index("indices:admin/refresh_search_analyzers", "logs", false)
)]
fn a_refresh_of_analyzers_is_of_an_index(#[case] path: &str, #[case] expected: Access) {
    assert_eq!(classify("POST", path), expected);
}

#[rstest]
#[case::dangling("GET", "/_dangling", "cluster:admin/indices/dangling/list")]
#[case::import("POST", "/_dangling/u", "cluster:admin/indices/dangling/import")]
#[case::delete("DELETE", "/_dangling/u", "cluster:admin/indices/dangling/delete")]
#[case::prune("POST", "/_filecache/prune", "cluster:admin/filecache/prune")]
#[case::prune_blocks("POST", "/_blockcache/prune", "cluster:admin/blockcache/prune")]
#[case::describe(
    "GET",
    "/_cluster/settings/_describe",
    "cluster:monitor/settings/describe"
)]
#[case::pit_segments("GET", "/_cat/pit_segments", "indices:monitor/point_in_time/segments")]
#[case::every_pit(
    "GET",
    "/_cat/pit_segments/_all",
    "indices:monitor/point_in_time/segments"
)]
#[case::indices_of_a_snapshot("GET", "/_snapshot/r/s/i/_status", "cluster:admin/snapshot/status")]
#[case::exclude_a_node(
    "POST",
    "/_cluster/voting_config_exclusions/n1",
    "cluster:admin/voting_config/add_exclusions"
)]
fn what_nodes_hold_needs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &'static str,
) {
    assert_eq!(classify(method, path), cluster(&[action]));
}
