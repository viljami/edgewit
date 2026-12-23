//! The actions of the APIs that are plugins in OpenSearch, and of Edgewit's own forwarding.

use super::{Access, UNCLASSIFIED, cluster, index};

pub(super) fn ism(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        (["policies"], _) => "cluster:admin/opendistro/ism/policy/search",
        (["policies", _], "GET" | "HEAD") => "cluster:admin/opendistro/ism/policy/get",
        (["policies", _], "DELETE") => "cluster:admin/opendistro/ism/policy/delete",
        (["policies", _], _) => "cluster:admin/opendistro/ism/policy/write",
        (["add", ..], _) => "cluster:admin/opendistro/ism/managedindex/add",
        (["remove", ..], _) => "cluster:admin/opendistro/ism/managedindex/remove",
        (["explain", ..], _) => "cluster:admin/opendistro/ism/managedindex/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

pub(super) fn rollups(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        ([], _) => "cluster:admin/opendistro/rollup/search",
        ([_], "GET" | "HEAD") => "cluster:admin/opendistro/rollup/get",
        ([_], "DELETE") => "cluster:admin/opendistro/rollup/delete",
        ([_], _) => "cluster:admin/opendistro/rollup/index",
        ([_, "_start"], _) => "cluster:admin/opendistro/rollup/start",
        ([_, "_stop"], _) => "cluster:admin/opendistro/rollup/stop",
        ([_, "_explain"], _) => "cluster:admin/opendistro/rollup/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

pub(super) fn snapshot_management(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        ([], _) => "cluster:admin/opensearch/snapshot_management/policy/search",
        ([_], "GET" | "HEAD") => "cluster:admin/opensearch/snapshot_management/policy/get",
        ([_], "DELETE") => "cluster:admin/opensearch/snapshot_management/policy/delete",
        ([_], _) => "cluster:admin/opensearch/snapshot_management/policy/write",
        ([_, "_start"], _) => "cluster:admin/opensearch/snapshot_management/policy/start",
        ([_, "_stop"], _) => "cluster:admin/opensearch/snapshot_management/policy/stop",
        ([_, "_explain"], _) => "cluster:admin/opensearch/snapshot_management/policy/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

/// The replication plugin's actions: on a follower index (ADR 0087) and on the auto-follow rules (ADR 0089).
pub(super) fn replication(rest: &[&str]) -> Access {
    let action = match rest {
        ["_autofollow"] => {
            return cluster(&["cluster:admin/plugins/replication/autofollow/update"]);
        }
        ["autofollow_stats"] => {
            return cluster(&["indices:admin/plugins/replication/autofollow/stats"]);
        }
        ["follower_stats"] => {
            return cluster(&["indices:admin/plugins/replication/follower/stats"]);
        }
        ["leader_stats"] => return cluster(&["indices:admin/plugins/replication/index/stats"]),
        [_, "_start"] => "indices:admin/plugins/replication/index/start",
        [_, "_pause"] => "indices:admin/plugins/replication/index/pause",
        [_, "_resume"] => "indices:admin/plugins/replication/index/resume",
        [_, "_stop"] => "indices:admin/plugins/replication/index/stop",
        [_, "_status"] => "indices:admin/plugins/replication/index/status_check",
        _ => return cluster(&[UNCLASSIFIED]),
    };
    index(action, rest[0])
}

pub(super) fn notifications(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        ("GET" | "HEAD", ["configs", ..]) => "cluster:admin/opensearch/notifications/configs/get",
        ("POST", ["configs"]) => "cluster:admin/opensearch/notifications/configs/create",
        ("PUT", ["configs", _]) => "cluster:admin/opensearch/notifications/configs/update",
        ("DELETE", ["configs", ..]) => "cluster:admin/opensearch/notifications/configs/delete",
        (_, ["features"]) => "cluster:admin/opensearch/notifications/features",
        (_, ["channels"]) => "cluster:admin/opensearch/notifications/channels/get",
        (_, ["feature", "test", _]) => "cluster:admin/opensearch/notifications/test_message",
        _ => UNCLASSIFIED,
    }])
}

/// Edgewit's own forwarding rules (ADR 0129); a rule's indices are checked where its body is read.
pub(super) fn forwarding(method: &str, rest: &[&str]) -> &'static str {
    match (method, rest) {
        ("GET" | "HEAD", _) => "cluster:admin/edgewit/forward/get",
        ("DELETE", _) => "cluster:admin/edgewit/forward/delete",
        (_, [_, "_pause"]) => "cluster:admin/edgewit/forward/pause",
        (_, [_, "_resume"]) => "cluster:admin/edgewit/forward/resume",
        _ => "cluster:admin/edgewit/forward/put",
    }
}
