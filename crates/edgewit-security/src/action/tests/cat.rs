//! The permissions of `_cat`. A path that nobody listed is refused, so each has a case here.

use rstest::rstest;

use super::{classify, cluster, index};

#[rstest]
#[case::nodes("nodes", &["cluster:monitor/state", "cluster:monitor/nodes/info", "cluster:monitor/nodes/stats"])]
#[case::plugins("plugins", &["cluster:monitor/nodes/info"])]
#[case::master("master", &["cluster:monitor/state"])]
#[case::cluster_manager("cluster_manager", &["cluster:monitor/state"])]
#[case::pending_tasks("pending_tasks", &["cluster:monitor/task"])]
#[case::thread_pool("thread_pool", &["cluster:monitor/nodes/info", "cluster:monitor/nodes/stats"])]
#[case::a_thread_pool("thread_pool/search", &["cluster:monitor/nodes/info", "cluster:monitor/nodes/stats"])]
#[case::repositories("repositories", &["cluster:admin/repository/get"])]
#[case::every_fielddata("fielddata", &["cluster:monitor/nodes/stats"])]
#[case::every_allocation("allocation", &["cluster:monitor/state", "cluster:monitor/nodes/stats"])]
#[case::every_snapshot("snapshots", &["cluster:admin/snapshot/get"])]
#[case::templates("templates", &["indices:admin/template/get", "indices:admin/index_template/get"])]
#[case::a_template("templates/logs*", &["indices:admin/template/get", "indices:admin/index_template/get"])]
fn a_table_of_the_cluster_needs_its_actions(#[case] table: &str, #[case] actions: &[&'static str]) {
    assert_eq!(classify("GET", &format!("/_cat/{table}")), cluster(actions));
}

/// Without an index, a table shows every one that the user may see.
#[rstest]
#[case::indices("indices", "indices:monitor/stats")]
#[case::shards("shards", "indices:monitor/stats")]
#[case::segments("segments", "indices:monitor/segments")]
#[case::segment_replication("segment_replication", "indices:monitor/segment_replication")]
#[case::recovery("recovery", "indices:monitor/recovery")]
#[case::count("count", "indices:data/read/search")]
fn a_table_of_indices_needs_its_action_on_them(
    #[case] table: &str,
    #[case] action: &'static str,
    #[values(None, Some("logs"), Some("logs-*,-logs-1"))] of: Option<&str>,
) {
    let path = of.map_or(format!("/_cat/{table}"), |of| format!("/_cat/{table}/{of}"));
    let expected = index(action, of.unwrap_or("*"), false);
    assert_eq!(classify("GET", &path), expected);
}

/// The name in the path is that of an alias, so the indices are all.
#[rstest]
fn aliases_are_those_of_every_index(#[values("/_cat/aliases", "/_cat/aliases/logs")] path: &str) {
    let expected = index("indices:admin/aliases/get", "*", false);
    assert_eq!(classify("GET", path), expected);
}
