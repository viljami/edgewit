//! The actions of `_cat`.

use super::{Access, UNCLASSIFIED, cluster, index};

pub(super) fn action(rest: &[&str]) -> Access {
    match rest {
        // The list of the paths, which shows nothing of the cluster.
        [] => cluster(&[]),
        ["tasks"] => cluster(&["cluster:monitor/tasks/lists"]),
        ["health"] => cluster(&["cluster:monitor/health"]),
        ["nodes"] => cluster(&[
            "cluster:monitor/state",
            "cluster:monitor/nodes/info",
            "cluster:monitor/nodes/stats",
        ]),
        ["plugins"] => cluster(&["cluster:monitor/nodes/info"]),
        ["nodeattrs"] => cluster(&["cluster:monitor/state", "cluster:monitor/nodes/info"]),
        ["fielddata", ..] => cluster(&["cluster:monitor/nodes/stats"]),
        ["master" | "cluster_manager"] => cluster(&["cluster:monitor/state"]),
        ["allocation", ..] => cluster(&["cluster:monitor/state", "cluster:monitor/nodes/stats"]),
        ["pending_tasks"] => cluster(&["cluster:monitor/task"]),
        ["thread_pool", ..] => {
            cluster(&["cluster:monitor/nodes/info", "cluster:monitor/nodes/stats"])
        }
        ["repositories"] => cluster(&["cluster:admin/repository/get"]),
        ["snapshots", ..] => cluster(&["cluster:admin/snapshot/get"]),
        ["segments"] => index("indices:monitor/segments", "*"),
        ["segments", target] => index("indices:monitor/segments", target),
        ["segment_replication"] => index("indices:monitor/segment_replication", "*"),
        ["segment_replication", target] => index("indices:monitor/segment_replication", target),
        ["pit_segments"] | ["pit_segments", "_all"] => {
            cluster(&["indices:monitor/point_in_time/segments"])
        }
        ["recovery"] => index("indices:monitor/recovery", "*"),
        ["recovery", target] => index("indices:monitor/recovery", target),
        ["templates", ..] => cluster(&[
            "indices:admin/template/get",
            "indices:admin/index_template/get",
        ]),
        ["indices" | "shards"] => index("indices:monitor/stats", "*"),
        ["indices" | "shards", target] => index("indices:monitor/stats", target),
        ["count"] => index("indices:data/read/search", "*"),
        ["count", target] => index("indices:data/read/search", target),
        ["aliases", ..] => index("indices:admin/aliases/get", "*"),
        _ => cluster(&[UNCLASSIFIED]),
    }
}
