//! The actions of the endpoints under `/_cluster`.

use super::{Access, UNCLASSIFIED, cluster};

/// The action of `method` on `/_cluster/` and `rest`.
pub(super) fn action(method: &str, rest: &[&str]) -> Access {
    let reading = matches!(method, "GET" | "HEAD");
    let action = match rest {
        ["settings", "_describe"] => "cluster:monitor/settings/describe",
        ["settings"] if reading => "cluster:monitor/state",
        ["settings"] => "cluster:admin/settings/update",
        ["state", ..] => "cluster:monitor/state",
        ["health", ..] => "cluster:monitor/health",
        ["stats", ..] => "cluster:monitor/stats",
        ["allocation", "explain"] => "cluster:monitor/allocation/explain",
        ["reroute"] => "cluster:admin/reroute",
        ["pending_tasks"] => "cluster:monitor/task",
        ["decommission", "awareness", ..] => match method {
            "PUT" => "cluster:admin/decommission/awareness/put",
            "DELETE" => "cluster:admin/decommission/awareness/delete",
            _ => "cluster:admin/decommission/awareness/get",
        },
        ["deployment", ..] if reading => "cluster:monitor/deployment/get",
        ["deployment", ..] => "cluster:admin/deployment/transition",
        ["routing", "awareness", ..] => match method {
            "PUT" => "cluster:admin/routing/awareness/weights/put",
            "DELETE" => "cluster:admin/routing/awareness/weights/delete",
            _ => "cluster:admin/routing/awareness/weights/get",
        },
        ["voting_config_exclusions"] if method == "DELETE" => {
            "cluster:admin/voting_config/clear_exclusions"
        }
        ["voting_config_exclusions", ..] => "cluster:admin/voting_config/add_exclusions",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}
