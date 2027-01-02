//! The actions of the APIs that are plugins in OpenSearch, and of Edgewit's own forwarding.

mod security_analytics;

use super::{Access, Body, Required, UNCLASSIFIED, body, cluster, index};

/// The action of `/_plugins/` and then `path`.
pub(super) fn action(method: &str, path: &[&str]) -> Access {
    match path {
        ["_ism", rest @ ..] => ism(method, rest),
        ["_rollup", "jobs", rest @ ..] => rollups(method, rest),
        ["_transform", rest @ ..] => transforms(method, rest),
        ["_sm", "policies", rest @ ..] => snapshot_management(method, rest),
        ["_anomaly_detection", rest @ ..] => anomaly_detection(method, rest),
        ["_forecast", rest @ ..] => forecasts(method, rest),
        ["_alerting", rest @ ..] => alerting(method, rest),
        ["_security_analytics", rest @ ..] => security_analytics::action(method, rest),
        ["_notifications", rest @ ..] => notifications(method, rest),
        ["_ml", rest @ ..] => super::ml::action(method, rest),
        ["_flow_framework", rest @ ..] => super::flow::action(method, rest),
        ["_replication", rest @ ..] => replication(rest),
        ["_neural", "stats", ..] | ["_neural", _, "stats", ..] => {
            cluster(&["cluster:admin/neural_stats_action"])
        }
        ["_ltr", ..] => cluster(&["cluster:admin/ltr/stats"]),
        ["_search_relevance", rest @ ..] => search_relevance(method, rest),
        ["_observability", rest @ ..] => cluster(&[match (method, rest) {
            ("POST", ["object"]) => "cluster:admin/opensearch/observability/create",
            ("PUT", ["object", _]) => "cluster:admin/opensearch/observability/update",
            ("DELETE", ["object"] | ["object", _]) => {
                "cluster:admin/opensearch/observability/delete"
            }
            ("GET" | "HEAD", ["object"] | ["object", _]) => {
                "cluster:admin/opensearch/observability/get"
            }
            // OpenSearch's plugin asks nobody who reads its numbers for a permission: signing in is enough.
            ("GET" | "HEAD", ["_local", "stats"]) => return cluster(&[]),
            _ => UNCLASSIFIED,
        }]),
        ["geospatial", "geojson", "_upload"] => cluster(&[
            "cluster:admin/upload_geojson_action",
            // OpenSearch turns the features into documents with a pipeline that it keeps for as long.
            "cluster:admin/ingest/pipeline/put",
            "cluster:admin/ingest/pipeline/delete",
        ]),
        ["geospatial", "_upload", "stats"] => cluster(&["cluster:admin/geospatial/stats"]),
        ["geospatial", "ip2geo", "datasource", rest @ ..] => cluster(&[match (method, rest) {
            ("GET" | "HEAD", [] | [_]) => "cluster:admin/geospatial/datasource/get",
            ("PUT", [_]) => "cluster:admin/geospatial/datasource/put",
            ("DELETE", [_]) => "cluster:admin/geospatial/datasource/delete",
            ("PUT", [_, "_settings"]) => "cluster:admin/geospatial/datasource/update",
            _ => UNCLASSIFIED,
        }]),
        // OpenSearch runs SQL without an action of its own: only the indices of a statement are checked, and a cursor
        // belongs to the user who opened it.
        ["_sql"] | ["_sql", "_explain"] => body(&[], Body::Sql),
        ["_ppl"] | ["_ppl", "_explain"] => body(&["cluster:admin/opensearch/ppl"], Body::Ppl),
        ["_query", rest @ ..] => cluster(&[match (method, rest) {
            ("PUT", ["settings"]) => "cluster:admin/settings/update",
            ("GET" | "HEAD", ["_datasources"] | ["_datasources", _]) => {
                "cluster:admin/opensearch/ql/datasources/read"
            }
            ("POST", ["_datasources"]) => "cluster:admin/opensearch/ql/datasources/create",
            ("PUT", ["_datasources"]) => "cluster:admin/opensearch/ql/datasources/update",
            ("PATCH", ["_datasources"]) => "cluster:admin/opensearch/ql/datasources/patch",
            ("DELETE", ["_datasources", _]) => "cluster:admin/opensearch/ql/datasources/delete",
            _ => UNCLASSIFIED,
        }]),
        ["_directquery", rest @ ..] => cluster(&[match (method, rest) {
            ("POST", ["_query", _]) => "cluster:admin/opensearch/direct_query/read/query",
            ("GET" | "HEAD", ["_resources", _, _, ..]) => {
                "cluster:admin/opensearch/direct_query/read/resources"
            }
            ("POST" | "DELETE", ["_resources", _, _, ..]) => {
                "cluster:admin/opensearch/direct_query/write/resources"
            }
            _ => UNCLASSIFIED,
        }]),
        ["ubi", "initialize"] => index("indices:admin/create", "ubi_queries,ubi_events"),
        ["_asynchronous_search"] => asynchronous_search("*"),
        ["_asynchronous_search", rest @ ..] => cluster(&[match (method, rest) {
            ("GET", ["stats"] | ["_nodes", _, "stats"]) => {
                "cluster:admin/opendistro/asynchronous_search/stats"
            }
            ("GET", [_]) => "cluster:admin/opendistro/asynchronous_search/get",
            ("DELETE", [_]) => "cluster:admin/opendistro/asynchronous_search/delete",
            _ => UNCLASSIFIED,
        }]),
        ["_knn", "models", rest @ ..] => cluster(match (method, rest) {
            ("GET" | "HEAD" | "POST", ["_search"]) => &["cluster:admin/knn_search_model_action"],
            ("POST", ["_train"] | [_, "_train"]) => &[
                "cluster:admin/knn_training_job_router_action",
                "cluster:admin/knn_training_job_route_decision_info_action",
                "cluster:admin/knn_training_model_action",
            ],
            ("GET" | "HEAD", [_]) => &["cluster:admin/knn_get_model_action"],
            ("DELETE", [_]) => &["cluster:admin/knn_delete_model_action"],
            _ => &[UNCLASSIFIED],
        }),
        ["_knn", "warmup", _] => cluster(&["cluster:admin/knn_warmup_action"]),
        ["_knn", "stats", ..] | ["_knn", _, "stats", ..] => {
            cluster(&["cluster:admin/knn_stats_action"])
        }
        ["_knn", "clear_cache", _] => cluster(&["cluster:admin/clear_cache_action"]),
        ["_refresh_search_analyzers", target] => {
            index("indices:admin/refresh_search_analyzers", target)
        }
        // Nobody needs a permission for the counts of a node, and the last is refused for want of an index.
        ["_sql", "close"] | ["_sql" | "_ppl", "stats"] | ["_refresh_search_analyzers"] => {
            cluster(&[])
        }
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
            (["_suggest", _], _) => "cluster:admin/opendistro/ad/detector/suggest",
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
        [_, "_update"] => "indices:admin/plugins/replication/index/update",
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
        ("GET" | "POST", ["comments", "_search"]) => {
            "cluster:admin/opensearch/alerting/comments/search"
        }
        ("POST" | "PUT", ["comments", _]) => "cluster:admin/opensearch/alerting/comments/write",
        ("DELETE", ["comments", _]) => "cluster:admin/opensearch/alerting/comments/delete",
        ("GET", ["workflows", "alerts"]) => "cluster:admin/opensearch/alerting/workflow_alerts/get",
        ("POST", ["workflows", _, "_execute"]) => {
            "cluster:admin/opensearch/alerting/workflow/execute"
        }
        ("POST", ["workflows", _, "_acknowledge", "alerts"]) => {
            "cluster:admin/opendistro/alerting/chained_alerts/ack"
        }
        ("GET" | "HEAD", ["workflows", _]) => "cluster:admin/opensearch/alerting/workflow/get",
        ("POST", ["workflows"]) | ("PUT", ["workflows", _]) => {
            "cluster:admin/opensearch/alerting/workflow/write"
        }
        ("DELETE", ["workflows", _]) => "cluster:admin/opensearch/alerting/workflow/delete",
        ("GET", ["remote", "indexes"]) => "cluster:admin/opensearch/alerting/remote/indexes/get",
        ("GET", ["findings", "_search"]) => "cluster:admin/opensearch/alerting/findings/get",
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
        ("POST", ["feature", "send", _]) => "cluster:admin/opensearch/notifications/channel/send",
        (_, ["feature", "test", _]) => "cluster:admin/opensearch/notifications/test_notification",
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

/// The Search Relevance Workbench (ADR 0348). What an experiment searches is checked when it does.
fn search_relevance(method: &str, rest: &[&str]) -> Access {
    let action = match (method, rest) {
        ("POST", ["query_sets"]) => "cluster:admin/opensearch/search_relevance/queryset/create",
        ("PUT", ["query_sets"]) => "cluster:admin/opensearch/search_relevance/queryset/put",
        (_, ["query_sets", "_search"]) => {
            "cluster:admin/opensearch/search_relevance/queryset/search"
        }
        ("GET" | "HEAD", ["query_sets", ..]) => {
            "cluster:admin/opensearch/search_relevance/queryset/get"
        }
        ("DELETE", ["query_sets", _]) => {
            "cluster:admin/opensearch/search_relevance/queryset/delete"
        }
        ("PUT", ["search_configurations"]) => {
            "cluster:admin/opensearch/search_relevance/search_configuration/create"
        }
        (_, ["search_configurations", "_search"]) => {
            "cluster:admin/opensearch/search_relevance/search_configuration/search"
        }
        ("GET" | "HEAD", ["search_configurations", ..]) => {
            "cluster:admin/opensearch/search_relevance/search_configuration/get"
        }
        ("DELETE", ["search_configurations", _]) => {
            "cluster:admin/opensearch/search_relevance/search_configuration/delete"
        }
        ("PUT", ["judgments"]) => "cluster:admin/opensearch/search_relevance/judgment/create",
        (_, ["judgments", "_search"]) => {
            "cluster:admin/opensearch/search_relevance/judgment/search"
        }
        ("GET" | "HEAD", ["judgments", ..]) => {
            "cluster:admin/opensearch/search_relevance/judgment/get"
        }
        ("PUT", ["judgments", _]) => {
            "cluster:admin/opensearch/search_relevance/judgment/update_ratings"
        }
        ("POST", ["judgments", _, "_retry"]) => {
            "cluster:admin/opensearch/search_relevance/judgment/retry"
        }
        ("DELETE", ["judgments", _]) => "cluster:admin/opensearch/search_relevance/judgment/delete",
        ("PUT", ["experiments"]) => "cluster:admin/opensearch/search_relevance/experiment/create",
        ("POST", ["experiments", "schedule"]) => {
            "cluster:admin/opensearch/search_relevance/scheduledexperiment/create"
        }
        ("GET" | "HEAD", ["experiments", "schedule", ..]) => {
            "cluster:admin/opensearch/search_relevance/scheduledexperiment/get"
        }
        ("DELETE", ["experiments", "schedule", _]) => {
            "cluster:admin/opensearch/search_relevance/scheduledexperiment/delete"
        }
        (_, ["stats", ..] | [_, "stats", ..]) => "cluster:admin/search_relevance_stats_action",
        (_, ["experiments", "_search"]) => {
            "cluster:admin/opensearch/search_relevance/experiment/search"
        }
        (_, ["experiments", _, "validate"]) => {
            "cluster:admin/opensearch/search_relevance/experiment/validate"
        }
        ("GET" | "HEAD", ["experiments", ..]) => {
            "cluster:admin/opensearch/search_relevance/experiment/get"
        }
        ("DELETE", ["experiments", _]) => {
            "cluster:admin/opensearch/search_relevance/experiment/delete"
        }
        ("PATCH", ["experiments", _]) => {
            "cluster:admin/opensearch/search_relevance/experiment/patch"
        }
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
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

/// What a request to `/_plugins/_forecast` and the segments `rest` needs.
fn forecasts(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        (["stats", ..] | [_, "stats", ..], _) => "cluster:admin/plugin/forecast/forecaster/stats",
        (["forecasters", rest @ ..], method) => match (rest, method) {
            ([], "POST") | ([_], "PUT") => "cluster:admin/plugin/forecast/forecaster/write",
            (["count" | "match"], _) => "cluster:admin/plugin/forecast/forecaster/info",
            (["_search"], _) => "cluster:admin/plugin/forecast/forecasters/search",
            (["_validate", ..], _) => "cluster:admin/plugin/forecast/forecaster/validate",
            (["_suggest", _], _) => "cluster:admin/plugin/forecast/forecaster/suggest",
            (["tasks", "_search"], _) => "cluster:admin/plugin/forecast/tasks/search",
            ([_, "results", "_topForecasts"], _) => {
                "cluster:admin/plugin/forecast/result/topForecasts"
            }
            ([_, "_start" | "_stop"], _) => {
                "cluster:admin/plugin/forecast/forecaster/jobmanagement"
            }
            ([_, "_run_once"], _) => "cluster:admin/plugin/forecast/forecaster/runOnce",
            ([_], "GET" | "HEAD") | ([_, "_profile", ..], _) => {
                "cluster:admin/plugin/forecast/forecasters/get"
            }
            ([_], "DELETE") => "cluster:admin/plugin/forecast/forecaster/delete",
            _ => UNCLASSIFIED,
        },
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}
