//! The actions of workload management.

use super::{Access, cluster};

/// What a node counted of its workload groups.
pub(super) const STATS: &str = "cluster:monitor/wlm/stats";

/// The action of `method` on `/_insights/` and `rest`: searches of all users with their sources, and the settings of what is kept.
pub(super) fn insights(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (rest, method) {
        (["live_queries"], _) => "cluster:admin/opensearch/insights/live_queries",
        (["health_stats"], _) => "cluster:admin/opensearch/insights/health_stats",
        (["settings", ..], "PUT") => "cluster:admin/opensearch/insights/settings/update",
        (["settings", ..], _) => "cluster:admin/opensearch/insights/settings/get",
        _ => "cluster:admin/opensearch/insights/top_queries",
    }])
}

/// The action of `method` on `/_wlm/` and `rest`.
pub(super) fn action(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        (["workload_group", ..], "GET" | "HEAD") => {
            "cluster:admin/opensearch/wlm/workload_group/_get"
        }
        (["workload_group", ..], "DELETE") => "cluster:admin/opensearch/wlm/workload_group/_delete",
        (["workload_group"], _) => "cluster:admin/opensearch/wlm/workload_group/_create",
        (["workload_group", ..], _) => "cluster:admin/opensearch/wlm/workload_group/_update",
        _ => STATS,
    };
    cluster(&[action])
}

/// The action of `method` on `/_rules/` and `rest`.
pub(super) fn rules(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        ("GET" | "HEAD", _) => "cluster:admin/opensearch/rule/_get",
        ("DELETE", _) => "cluster:admin/opensearch/rule/_delete",
        (_, [_, _, ..]) => "cluster:admin/opensearch/rule/_update",
        _ => "cluster:admin/opensearch/rule/_create",
    }])
}
