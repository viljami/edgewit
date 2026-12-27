//! The actions of the endpoints under `/_nodes` and `/_tasks`.

use super::{Access, UNCLASSIFIED, cluster};

/// The action of `/_nodes` and `rest`.
pub(super) fn action(rest: &[&str]) -> Access {
    cluster(&[match rest {
        ["reload_secure_settings"] | [_, "reload_secure_settings"] => {
            "cluster:admin/nodes/reload_secure_settings"
        }
        _ if rest.contains(&"stats") => "cluster:monitor/nodes/stats",
        _ if rest.contains(&"usage") => "cluster:monitor/nodes/usage",
        ["hot_threads"] | [_, "hot_threads"] => "cluster:monitor/nodes/hot_threads",
        _ => "cluster:monitor/nodes/info",
    }])
}

/// `/_tasks…`.
pub(super) fn tasks(method: &str, rest: &[&str]) -> Access {
    cluster(match rest {
        [] => &["cluster:monitor/tasks/lists"],
        ["_cancel"] | [_, "_cancel"] => &["cluster:admin/tasks/cancel"],
        [_] if method == "DELETE" => &["cluster:admin/tasks/delete"],
        [_] => &["cluster:monitor/task/get"],
        _ => &[UNCLASSIFIED],
    })
}
