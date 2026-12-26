//! The actions of the APIs that are plugins in OpenSearch, and of Edgewit's own forwarding.

use super::{Access, Required, UNCLASSIFIED, cluster, index};

/// The action of `/_plugins/` and then `path`.
pub(super) fn action(method: &str, path: &[&str]) -> Access {
    match path {
        ["_ism", rest @ ..] => ism(method, rest),
        ["_rollup", "jobs", rest @ ..] => rollups(method, rest),
        ["_transform", rest @ ..] => transforms(method, rest),
        ["_sm", "policies", rest @ ..] => snapshot_management(method, rest),
        ["_anomaly_detection", rest @ ..] => anomaly_detection(method, rest),
        ["_alerting", rest @ ..] => alerting(method, rest),
        ["_notifications", rest @ ..] => notifications(method, rest),
        ["_ml", rest @ ..] => ml(method, rest),
        ["_replication", rest @ ..] => replication(rest),
        ["_ltr", ..] => cluster(&["cluster:admin/ltr/stats"]),
        ["_asynchronous_search"] => asynchronous_search("*"),
        ["_asynchronous_search", rest @ ..] => cluster(&[match (method, rest) {
            ("GET", ["stats"] | ["_nodes", _, "stats"]) => {
                "cluster:admin/opendistro/asynchronous_search/stats"
            }
            ("GET", [_]) => "cluster:admin/opendistro/asynchronous_search/get",
            ("DELETE", [_]) => "cluster:admin/opendistro/asynchronous_search/delete",
            _ => UNCLASSIFIED,
        }]),
        _ => cluster(&[UNCLASSIFIED]),
    }
}

/// A search of `target` in the background (ADR 0320): the user needs what the search needs, too.
pub(super) fn asynchronous_search(target: &str) -> Access {
    Access::Check(Required {
        cluster: vec!["cluster:admin/opendistro/asynchronous_search/submit"],
        indices: vec![("indices:data/read/search", target.to_owned())],
        ..Required::default()
    })
}

fn ism(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        (["policies"], _) => "cluster:admin/opendistro/ism/policy/search",
        (["policies", _], "GET" | "HEAD") => "cluster:admin/opendistro/ism/policy/get",
        (["policies", _], "DELETE") => "cluster:admin/opendistro/ism/policy/delete",
        (["policies", _], _) => "cluster:admin/opendistro/ism/policy/write",
        (["add", ..], _) => "cluster:admin/opendistro/ism/managedindex/add",
        (["remove", ..], _) => "cluster:admin/opendistro/ism/managedindex/remove",
        (["change_policy", ..], _) => "cluster:admin/opendistro/ism/managedindex/change",
        (["retry", ..], _) => "cluster:admin/opendistro/ism/managedindex/retry",
        (["simulate"], _) => "cluster:admin/opendistro/ism/policy/simulate",
        (["explain", ..], _) => "cluster:admin/opendistro/ism/managedindex/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

fn rollups(method: &str, rest: &[&str]) -> Access {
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

fn transforms(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        ([], "GET" | "HEAD") => "cluster:admin/opendistro/transform/get_transforms",
        ([] | ["_preview"], "POST") => "cluster:admin/opendistro/transform/preview",
        ([_], "GET" | "HEAD") => "cluster:admin/opendistro/transform/get",
        ([_], "DELETE") => "cluster:admin/opendistro/transform/delete",
        ([] | [_], _) => "cluster:admin/opendistro/transform/index",
        ([_, "_start"], _) => "cluster:admin/opendistro/transform/start",
        ([_, "_stop"], _) => "cluster:admin/opendistro/transform/stop",
        ([_, "_explain"], _) => "cluster:admin/opendistro/transform/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

fn anomaly_detection(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        (["stats", ..] | [_, "stats", ..], _) => "cluster:admin/opendistro/ad/detector/stats",
        (["detectors", rest @ ..], method) => match (rest, method) {
            ([], "POST") | ([_], "PUT") => "cluster:admin/opendistro/ad/detector/write",
            (["count" | "match"], _) => "cluster:admin/opendistro/ad/detector/info",
            (["_search"], _) => "cluster:admin/opendistro/ad/detector/search",
            (["_validate", ..], _) => "cluster:admin/opendistro/ad/detector/validate",
            (["_preview"] | [_, "_preview"], _) => "cluster:admin/opendistro/ad/detector/preview",
            (["tasks", "_search"], _) => "cluster:admin/opendistro/ad/tasks/search",
            (["results"], "DELETE") => "cluster:admin/opendistro/ad/results/delete",
            (["results", "_search", ..], _) => "cluster:admin/opendistro/ad/result/search",
            ([_, "results", "_topAnomalies"], _) => {
                "cluster:admin/opendistro/ad/result/topAnomalies"
            }
            ([_, "_start" | "_stop"], _) => "cluster:admin/opendistro/ad/detector/jobmanagement",
            ([_, "_profile", ..], _) | ([_], "GET" | "HEAD") => {
                "cluster:admin/opendistro/ad/detectors/get"
            }
            ([_], "DELETE") => "cluster:admin/opendistro/ad/detector/delete",
            _ => UNCLASSIFIED,
        },
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

fn snapshot_management(method: &str, rest: &[&str]) -> Access {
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
fn replication(rest: &[&str]) -> Access {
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

fn alerting(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        ("GET", ["monitors", "alerts"]) => "cluster:admin/opendistro/alerting/alerts/get",
        ("GET" | "POST", ["monitors", "_search"]) => {
            "cluster:admin/opendistro/alerting/monitor/search"
        }
        ("POST", ["monitors", "_execute"] | ["monitors", _, "_execute"]) => {
            "cluster:admin/opendistro/alerting/monitor/execute"
        }
        ("POST", ["monitors", _, "_acknowledge", "alerts"]) => {
            "cluster:admin/opendistro/alerting/alerts/ack"
        }
        ("GET" | "HEAD", ["monitors", _]) => "cluster:admin/opendistro/alerting/monitor/get",
        ("POST", ["monitors"]) | ("PUT", ["monitors", _]) => {
            "cluster:admin/opendistro/alerting/monitor/write"
        }
        ("DELETE", ["monitors", _]) => "cluster:admin/opendistro/alerting/monitor/delete",
        ("GET", ["stats"]) => "cluster:admin/opendistro/_scheduled_jobs/stats",
        _ => UNCLASSIFIED,
    }])
}

fn notifications(method: &str, rest: &[&str]) -> Access {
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

/// The actions of the ML Commons plugin (ADR 0340).
fn ml(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        (_, ["connectors", "_create"]) => "cluster:admin/opensearch/ml/create_connector",
        (_, ["connectors", "_search"]) => "cluster:admin/opensearch/ml/connectors/search",
        ("GET" | "HEAD", ["connectors", _]) => "cluster:admin/opensearch/ml/connectors/get",
        ("PUT", ["connectors", _]) => "cluster:admin/opensearch/ml/connectors/update",
        ("DELETE", ["connectors", _]) => "cluster:admin/opensearch/ml/connectors/delete",
        (_, ["models", "_register"]) => "cluster:admin/opensearch/ml/register_model",
        (_, ["models", "_search"]) => "cluster:admin/opensearch/ml/models/search",
        (_, ["models", _, "_deploy"]) => "cluster:admin/opensearch/ml/deploy_model",
        (_, ["models", "_undeploy"] | ["models", _, "_undeploy"]) => {
            "cluster:admin/opensearch/ml/undeploy_models"
        }
        (_, ["models", _, "_predict"] | ["_predict", _, _]) => {
            "cluster:admin/opensearch/ml/predict"
        }
        ("GET" | "HEAD", ["models", _]) => "cluster:admin/opensearch/ml/models/get",
        ("PUT", ["models", _]) => "cluster:admin/opensearch/ml/models/update",
        ("DELETE", ["models", _]) => "cluster:admin/opensearch/ml/models/delete",
        (_, ["model_groups", "_register"]) => "cluster:admin/opensearch/ml/register_model_group",
        (_, ["model_groups", "_search"]) => "cluster:admin/opensearch/ml/model_groups/search",
        ("GET" | "HEAD", ["model_groups", _]) => "cluster:admin/opensearch/ml/model_groups/get",
        ("PUT", ["model_groups", _]) => "cluster:admin/opensearch/ml/update_model_group",
        ("DELETE", ["model_groups", _]) => "cluster:admin/opensearch/ml/model_groups/delete",
        (_, ["tasks", "_search"]) => "cluster:admin/opensearch/ml/tasks/search",
        ("GET" | "HEAD", ["tasks", _]) => "cluster:admin/opensearch/ml/tasks/get",
        ("DELETE", ["tasks", _]) => "cluster:admin/opensearch/ml/tasks/delete",
        _ => UNCLASSIFIED,
    }])
}

/// Learning to rank (ADR 0347), under `/_ltr`. OpenSearch checks nothing before it reads or deletes what a store has;
/// here it takes what a list of the stores and a write need.
pub(super) fn ltr(method: &str, rest: &[&str]) -> Access {
    let (store, rest) = match rest {
        [name, rest @ ..] if !name.starts_with('_') => (Some(*name), rest),
        rest => (None, rest),
    };
    cluster(&[match (method, rest) {
        ("PUT", []) => {
            let store = store.map_or_else(
                || ".ltrstore".to_owned(),
                |name| format!(".ltrstore_{name}"),
            );
            return index("indices:admin/create", &store);
        }
        (_, ["_clearcache"]) => "cluster:admin/ltr/caches",
        (_, ["_cachestats"]) => "cluster:admin/ltr/caches/stats",
        (_, ["_featureset", _, "_addfeatures", ..]) => {
            "cluster:admin/ltr/store/add-features-to-set"
        }
        (_, ["_featureset", _, "_createmodel"]) => "cluster:admin/ltr/store/create-model-from-set",
        ("GET" | "HEAD", _) => "cluster:admin/ltr/featurestore/list",
        _ => "cluster:admin/ltr/featurestore/data",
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

#[cfg(test)]
mod tests;
