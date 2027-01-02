//! Which permissions the endpoints of plugins need.

use rstest::rstest;

use super::super::{
    Access, UNCLASSIFIED, classify,
    tests::{cluster, index},
};

#[rstest]
#[case::stores("GET", "/_ltr", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::store("GET", "/_ltr/films", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::store_delete("DELETE", "/_ltr/films", cluster(&["cluster:admin/ltr/featurestore/data"]))]
#[case::element("HEAD", "/_ltr/_feature/f", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::element_of_a_store("GET", "/_ltr/films/_model/m", cluster(&["cluster:admin/ltr/featurestore/list"]))]
#[case::element_write("PUT", "/_ltr/_feature/f", cluster(&["cluster:admin/ltr/featurestore/data"]))]
#[case::element_delete("DELETE", "/_ltr/films/_model/m", cluster(&["cluster:admin/ltr/featurestore/data"]))]
#[case::more_features("POST", "/_ltr/_featureset/s/_addfeatures", cluster(&["cluster:admin/ltr/store/add-features-to-set"]))]
#[case::stored_features("POST", "/_ltr/films/_featureset/s/_addfeatures/f*", cluster(&["cluster:admin/ltr/store/add-features-to-set"]))]
#[case::model_of_a_set("POST", "/_ltr/_featureset/s/_createmodel", cluster(&["cluster:admin/ltr/store/create-model-from-set"]))]
#[case::caches("GET", "/_ltr/_cachestats", cluster(&["cluster:admin/ltr/caches/stats"]))]
#[case::clear("POST", "/_ltr/films/_clearcache", cluster(&["cluster:admin/ltr/caches"]))]
#[case::stats("GET", "/_plugins/_ltr/stats/stores", cluster(&["cluster:admin/ltr/stats"]))]
#[case::stats_of_nodes("GET", "/_plugins/_ltr/n1/stats", cluster(&["cluster:admin/ltr/stats"]))]
#[case::neural_stats("GET", "/_plugins/_neural/stats", cluster(&["cluster:admin/neural_stats_action"]))]
#[case::neural_stats_of_nodes("GET", "/_plugins/_neural/n1/stats/x", cluster(&["cluster:admin/neural_stats_action"]))]
#[case::store_create("PUT", "/_ltr", index("indices:admin/create", ".ltrstore", false))]
#[case::named_store_create(
    "PUT",
    "/_ltr/films",
    index("indices:admin/create", ".ltrstore_films", false)
)]
fn learning_to_rank_needs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    assert_eq!(classify(method, path), expected);
}

#[rstest]
#[case::queryset_all("GET", "query_sets", "queryset/get")]
#[case::queryset_one("GET", "query_sets/x", "queryset/get")]
#[case::queryset_one_head("HEAD", "query_sets/x", "queryset/get")]
#[case::queryset_search("GET", "query_sets/_search", "queryset/search")]
#[case::queryset_search_post("POST", "query_sets/_search", "queryset/search")]
#[case::queryset_delete("DELETE", "query_sets/x", "queryset/delete")]
#[case::queryset_put("PUT", "query_sets", "queryset/put")]
#[case::queryset_sample("POST", "query_sets", "queryset/create")]
#[case::search_configuration_all("GET", "search_configurations", "search_configuration/get")]
#[case::search_configuration_one("GET", "search_configurations/x", "search_configuration/get")]
#[case::search_configuration_one_head(
    "HEAD",
    "search_configurations/x",
    "search_configuration/get"
)]
#[case::search_configuration_search(
    "GET",
    "search_configurations/_search",
    "search_configuration/search"
)]
#[case::search_configuration_search_post(
    "POST",
    "search_configurations/_search",
    "search_configuration/search"
)]
#[case::search_configuration_delete(
    "DELETE",
    "search_configurations/x",
    "search_configuration/delete"
)]
#[case::search_configuration_put("PUT", "search_configurations", "search_configuration/create")]
#[case::judgment_all("GET", "judgments", "judgment/get")]
#[case::judgment_one("GET", "judgments/x", "judgment/get")]
#[case::judgment_one_head("HEAD", "judgments/x", "judgment/get")]
#[case::judgment_search("GET", "judgments/_search", "judgment/search")]
#[case::judgment_search_post("POST", "judgments/_search", "judgment/search")]
#[case::judgment_delete("DELETE", "judgments/x", "judgment/delete")]
#[case::judgment_put("PUT", "judgments", "judgment/create")]
#[case::experiment_all("GET", "experiments", "experiment/get")]
#[case::experiment_one("GET", "experiments/x", "experiment/get")]
#[case::experiment_one_head("HEAD", "experiments/x", "experiment/get")]
#[case::experiment_search("GET", "experiments/_search", "experiment/search")]
#[case::experiment_search_post("POST", "experiments/_search", "experiment/search")]
#[case::experiment_delete("DELETE", "experiments/x", "experiment/delete")]
#[case::experiment_put("PUT", "experiments", "experiment/create")]
#[case::experiment_patch("PATCH", "experiments/x", "experiment/patch")]
#[case::experiment_validate("GET", "experiments/x/validate", "experiment/validate")]
#[case::judgment_correct("PUT", "judgments/x", "judgment/update_ratings")]
#[case::judgment_retry("POST", "judgments/x/_retry", "judgment/retry")]
#[case::schedule_put("POST", "experiments/schedule", "scheduledexperiment/create")]
#[case::schedule_all("GET", "experiments/schedule", "scheduledexperiment/get")]
#[case::schedule_one("GET", "experiments/schedule/x", "scheduledexperiment/get")]
#[case::schedule_one_head("HEAD", "experiments/schedule/x", "scheduledexperiment/get")]
#[case::schedule_delete("DELETE", "experiments/schedule/x", "scheduledexperiment/delete")]
fn search_relevance_needs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &str,
) {
    let expected = format!("cluster:admin/opensearch/search_relevance/{action}");
    let path = format!("/_plugins/_search_relevance/{path}");
    let Access::Check(needed) = classify(method, &path) else {
        panic!("{path} needs no permission");
    };
    assert_eq!(needed.cluster, [expected]);
}

#[rstest]
#[case::all("stats")]
#[case::one("stats/experiment_executions")]
#[case::of_a_node("n1/stats/experiment_executions")]
fn the_numbers_of_search_relevance_have_a_permission(#[case] path: &str) {
    let path = format!("/_plugins/_search_relevance/{path}");
    let expected = cluster(&["cluster:admin/search_relevance_stats_action"]);
    assert_eq!(classify("GET", &path), expected);
}

#[rstest]
#[case::method("PATCH", "query_sets")]
#[case::path("GET", "nothing")]
fn unknown_requests_of_search_relevance_are_not_classified(
    #[case] method: &str,
    #[case] path: &str,
) {
    let path = format!("/_plugins/_search_relevance/{path}");
    assert_eq!(classify(method, &path), cluster(&[UNCLASSIFIED]));
}

#[rstest]
#[case::create("POST", "object", "cluster:admin/opensearch/observability/create")]
#[case::list("GET", "object", "cluster:admin/opensearch/observability/get")]
#[case::get("GET", "object/x", "cluster:admin/opensearch/observability/get")]
#[case::update("PUT", "object/x", "cluster:admin/opensearch/observability/update")]
#[case::delete("DELETE", "object/x", "cluster:admin/opensearch/observability/delete")]
#[case::delete_many("DELETE", "object", "cluster:admin/opensearch/observability/delete")]
#[case::unknown("GET", "nothing", UNCLASSIFIED)]
fn saved_objects_need_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &'static str,
) {
    let path = format!("/_plugins/_observability/{path}");
    assert_eq!(classify(method, &path), cluster(&[action]));
}

#[test]
fn uploads_of_maps_need_what_they_do() {
    let path = "/_plugins/geospatial/geojson/_upload";
    let needed = cluster(&[
        "cluster:admin/upload_geojson_action",
        "cluster:admin/ingest/pipeline/put",
        "cluster:admin/ingest/pipeline/delete",
    ]);
    assert_eq!(classify("PUT", path), needed);
    let path = "/_plugins/geospatial/_upload/stats";
    let needed = cluster(&["cluster:admin/geospatial/stats"]);
    assert_eq!(classify("GET", path), needed);
}

#[rstest]
#[case::list("GET", "", "cluster:admin/geospatial/datasource/get")]
#[case::see("GET", "/d", "cluster:admin/geospatial/datasource/get")]
#[case::create("PUT", "/d", "cluster:admin/geospatial/datasource/put")]
#[case::remove("DELETE", "/d", "cluster:admin/geospatial/datasource/delete")]
#[case::change("PUT", "/d/_settings", "cluster:admin/geospatial/datasource/update")]
fn datasources_need_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &'static str,
) {
    let path = format!("/_plugins/geospatial/ip2geo/datasource{path}");
    assert_eq!(classify(method, &path), cluster(&[action]));
}

#[rstest]
#[case::saved_objects("GET", "/_plugins/_observability/_local/stats")]
#[case::sql("GET", "/_plugins/_sql/stats")]
#[case::ppl("POST", "/_plugins/_ppl/stats")]
fn counts_need_no_permission(#[case] method: &str, #[case] path: &str) {
    assert_eq!(classify(method, path), cluster(&[]));
}

#[rstest]
#[case::settings("PUT", "settings", "cluster:admin/settings/update")]
#[case::list("GET", "_datasources", "cluster:admin/opensearch/ql/datasources/read")]
#[case::get(
    "GET",
    "_datasources/x",
    "cluster:admin/opensearch/ql/datasources/read"
)]
#[case::delete(
    "DELETE",
    "_datasources/x",
    "cluster:admin/opensearch/ql/datasources/delete"
)]
#[case::create(
    "POST",
    "_datasources",
    "cluster:admin/opensearch/ql/datasources/create"
)]
#[case::replace(
    "PUT",
    "_datasources",
    "cluster:admin/opensearch/ql/datasources/update"
)]
#[case::change(
    "PATCH",
    "_datasources",
    "cluster:admin/opensearch/ql/datasources/patch"
)]
#[case::unknown("GET", "settings", UNCLASSIFIED)]
fn what_sql_and_ppl_share_needs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &'static str,
) {
    let path = format!("/_plugins/_query/{path}");
    assert_eq!(classify(method, &path), cluster(&[action]));
}

#[rstest]
#[case::query(
    "POST",
    "_query/prom",
    "cluster:admin/opensearch/direct_query/read/query"
)]
#[case::read(
    "GET",
    "_resources/prom/api/v1/labels",
    "cluster:admin/opensearch/direct_query/read/resources"
)]
#[case::write(
    "POST",
    "_resources/prom/api/v1/rules/ns",
    "cluster:admin/opensearch/direct_query/write/resources"
)]
#[case::remove(
    "DELETE",
    "_resources/prom/alertmanager/api/v2/silence/s",
    "cluster:admin/opensearch/direct_query/write/resources"
)]
#[case::replace("PUT", "_resources/prom/api/v1/rules/ns", UNCLASSIFIED)]
#[case::nothing("GET", "_query/prom", UNCLASSIFIED)]
fn asking_a_data_source_needs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &'static str,
) {
    let path = format!("/_plugins/_directquery/{path}");
    assert_eq!(classify(method, &path), cluster(&[action]));
}

#[test]
fn the_indices_of_user_behavior_need_the_right_to_make_them() {
    assert_eq!(
        classify("POST", "/_plugins/ubi/initialize"),
        index("indices:admin/create", "ubi_queries,ubi_events", false)
    );
}

#[rstest]
#[case::monitor_create("POST", "monitors", "opendistro/alerting/monitor/write")]
#[case::monitor_replace("PUT", "monitors/a", "opendistro/alerting/monitor/write")]
#[case::monitor_get("GET", "monitors/a", "opendistro/alerting/monitor/get")]
#[case::monitor_search("GET", "monitors/_search", "opendistro/alerting/monitor/search")]
#[case::monitor_search_with_body("POST", "monitors/_search", "opendistro/alerting/monitor/search")]
#[case::monitor_delete("DELETE", "monitors/a", "opendistro/alerting/monitor/delete")]
#[case::monitor_run("POST", "monitors/a/_execute", "opendistro/alerting/monitor/execute")]
#[case::monitor_try("POST", "monitors/_execute", "opendistro/alerting/monitor/execute")]
#[case::monitor_findings("GET", "findings/_search", "opensearch/alerting/findings/get")]
#[case::monitor_alerts("GET", "monitors/alerts", "opendistro/alerting/alerts/get")]
#[case::monitor_acknowledge(
    "POST",
    "monitors/a/_acknowledge/alerts",
    "opendistro/alerting/alerts/ack"
)]
#[case::monitor_stats("GET", "stats", "opendistro/_scheduled_jobs/stats")]
#[case::workflow_make("POST", "workflows", "opensearch/alerting/workflow/write")]
#[case::workflow_replace("PUT", "workflows/a", "opensearch/alerting/workflow/write")]
#[case::workflow_get("GET", "workflows/a", "opensearch/alerting/workflow/get")]
#[case::workflow_delete("DELETE", "workflows/a", "opensearch/alerting/workflow/delete")]
#[case::workflow_run("POST", "workflows/a/_execute", "opensearch/alerting/workflow/execute")]
#[case::workflow_alerts("GET", "workflows/alerts", "opensearch/alerting/workflow_alerts/get")]
#[case::workflow_acknowledge(
    "POST",
    "workflows/a/_acknowledge/alerts",
    "opendistro/alerting/chained_alerts/ack"
)]
#[case::comment_write("POST", "comments/a", "opensearch/alerting/comments/write")]
#[case::comment_change("PUT", "comments/a", "opensearch/alerting/comments/write")]
#[case::comment_delete("DELETE", "comments/a", "opensearch/alerting/comments/delete")]
#[case::comment_search("GET", "comments/_search", "opensearch/alerting/comments/search")]
#[case::comment_search_with_body("POST", "comments/_search", "opensearch/alerting/comments/search")]
fn alerting_needs_permissions(#[case] method: &str, #[case] path: &str, #[case] action: &str) {
    let path = format!("/_plugins/_alerting/{path}");
    let Access::Check(needed) = classify(method, &path) else {
        panic!("{path} needs no permission");
    };
    assert_eq!(needed.cluster, [format!("cluster:admin/{action}")]);
}

#[rstest]
#[case::alerts("GET", "alerts", "opensearch/securityanalytics/alerts/get")]
#[case::findings("GET", "findings/_search", "opensearch/securityanalytics/findings/get")]
#[case::acknowledge(
    "POST",
    "detectors/d/_acknowledge/alerts",
    "opensearch/securityanalytics/alerts/ack"
)]
#[case::detector_search(
    "POST",
    "detectors/_search",
    "opensearch/securityanalytics/detector/search"
)]
#[case::detector_get("GET", "detectors/d", "opensearch/securityanalytics/detector/get")]
#[case::detector_new("POST", "detectors", "opensearch/securityanalytics/detector/write")]
#[case::detector_put("PUT", "detectors/d", "opensearch/securityanalytics/detector/write")]
#[case::detector_delete(
    "DELETE",
    "detectors/d",
    "opensearch/securityanalytics/detector/delete"
)]
#[case::rule_search("POST", "rules/_search", "opensearch/securityanalytics/rule/search")]
#[case::rule_types(
    "GET",
    "rules/categories",
    "opensearch/securityanalytics/rules/categories"
)]
#[case::rule_new("POST", "rules", "opensearch/securityanalytics/rule/write")]
#[case::rule_put("PUT", "rules/r", "opensearch/securityanalytics/rule/write")]
#[case::rule_delete("DELETE", "rules/r", "opensearch/securityanalytics/rule/delete")]
#[case::near(
    "GET",
    "findings/correlate",
    "opensearch/securityanalytics/correlations/findings"
)]
#[case::pairs(
    "GET",
    "correlations",
    "opensearch/securityanalytics/correlations/list"
)]
#[case::correlation_search(
    "POST",
    "correlation/rules/_search",
    "opensearch/securityanalytics/correlation/rule/search"
)]
#[case::correlation_new("POST", "correlation/rules", "index/correlation/rules/create")]
#[case::correlation_put("PUT", "correlation/rules/r", "index/correlation/rules/create")]
#[case::correlation_delete("DELETE", "correlation/rules/r", "index/correlation/rules/delete")]
fn security_analytics_needs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &str,
) {
    let action = format!("cluster:admin/{action}");
    let path = format!("/_plugins/_security_analytics/{path}");
    let Access::Check(needed) = classify(method, &path) else {
        panic!("{path} needs no permission");
    };
    assert_eq!(needed.cluster, [action]);
}

#[rstest]
#[case::create("POST", "", cluster(&["cluster:admin/opensearch/ml/memory/conversation/create"]))]
#[case::list("GET", "", cluster(&["cluster:admin/opensearch/ml/memory/conversation/list"]))]
#[case::search("POST", "/_search", cluster(&["cluster:admin/opensearch/ml/memory/conversation/search"]))]
#[case::one("GET", "/c", cluster(&["cluster:admin/opensearch/ml/memory/conversation/get"]))]
#[case::update("PUT", "/c", cluster(&["cluster:admin/opensearch/ml/memory/conversation/update"]))]
#[case::delete("DELETE", "/c", cluster(&["cluster:admin/opensearch/ml/memory/conversation/delete"]))]
#[case::message_create("POST", "/c/messages", cluster(&["cluster:admin/opensearch/ml/memory/interaction/create"]))]
#[case::messages("GET", "/c/messages", cluster(&["cluster:admin/opensearch/ml/memory/interaction/list"]))]
#[case::message_search("GET", "/c/_search", cluster(&["cluster:admin/opensearch/ml/memory/conversation/interaction/search"]))]
#[case::message("GET", "/message/m", cluster(&["cluster:admin/opensearch/ml/memory/interaction/get"]))]
#[case::message_update("PUT", "/message/m", cluster(&["cluster:admin/opensearch/ml/memory/interaction/update"]))]
#[case::traces("GET", "/message/m/traces", cluster(&["cluster:admin/opensearch/ml/memory/trace/get"]))]
fn conversations_need_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    let path = format!("/_plugins/_ml/memory{path}");
    assert_eq!(classify(method, &path), expected);
}

#[rstest]
#[case::register(
    "POST",
    "agents/_register",
    "cluster:admin/opensearch/ml/agents/register"
)]
#[case::search("GET", "agents/_search", "cluster:admin/opensearch/ml/agents/search")]
#[case::one("GET", "agents/a", "cluster:admin/opensearch/ml/agents/get")]
#[case::update("PUT", "agents/a", "cluster:admin/opensearch/ml/agents/update")]
#[case::delete("DELETE", "agents/a", "cluster:admin/opensearch/ml/agents/delete")]
#[case::run("POST", "agents/a/_execute", "cluster:admin/opensearch/ml/execute")]
#[case::run_a_tool(
    "POST",
    "tools/_execute/ListIndexTool",
    "cluster:admin/opensearch/ml/execute"
)]
#[case::tools("GET", "tools", "cluster:admin/opensearch/ml/tools/list")]
#[case::tool("GET", "tools/ListIndexTool", "cluster:admin/opensearch/ml/tools/get")]
#[case::serve("POST", "mcp", "cluster:admin/opensearch/ml/mcp/server")]
#[case::served("GET", "mcp/tools/_list", "cluster:admin/opensearch/ml/mcp_tools/list")]
#[case::serve_more(
    "POST",
    "mcp/tools/_register",
    "cluster:admin/opensearch/ml/mcp_tools/register"
)]
#[case::serve_others(
    "POST",
    "mcp/tools/_update",
    "cluster:admin/opensearch/ml/mcp_tools/update"
)]
#[case::serve_fewer(
    "POST",
    "mcp/tools/_remove",
    "cluster:admin/opensearch/ml/mcp_tools/remove"
)]
fn agents_need_permissions(#[case] method: &str, #[case] path: &str, #[case] action: &'static str) {
    let path = format!("/_plugins/_ml/{path}");
    assert_eq!(classify(method, &path), cluster(&[action]));
}

/// The memory of agents (ADR 0353).
#[rstest]
#[case::create("POST", "/_create", cluster(&["cluster:admin/opensearch/ml/memory_containers/create"]))]
#[case::search("POST", "/_search", cluster(&["cluster:admin/opensearch/ml/memory_containers/search"]))]
#[case::one("GET", "/c", cluster(&["cluster:admin/opensearch/ml/memory_containers/get"]))]
#[case::update("PUT", "/c", cluster(&["cluster:admin/opensearch/ml/memory_containers/update"]))]
#[case::delete("DELETE", "/c", cluster(&["cluster:admin/opensearch/ml/memory_containers/delete"]))]
#[case::add("POST", "/c/memories", cluster(&["cluster:admin/opensearch/ml/memory_containers/memories/add"]))]
#[case::memories("GET", "/c/memories/working/_search", cluster(&["cluster:admin/opensearch/ml/memory_containers/memories/search"]))]
#[case::by_meaning("POST", "/c/memories/long-term/_semantic_search", cluster(&["cluster:admin/opensearch/ml/memory_containers/memories/semantic_search"]))]
#[case::by_meaning_and_words("GET", "/c/memories/long-term/_hybrid_search", cluster(&["cluster:admin/opensearch/ml/memory_containers/memories/hybrid_search"]))]
#[case::by_query("POST", "/c/memories/working/_delete_by_query", cluster(&["cluster:admin/opensearch/ml/memory_containers/memories/delete_by_query"]))]
#[case::memory("GET", "/c/memories/working/m", cluster(&["cluster:admin/opensearch/ml/memory_containers/memory/get"]))]
#[case::memory_update("PUT", "/c/memories/working/m", cluster(&["cluster:admin/opensearch/ml/memory_containers/memory/update"]))]
#[case::memory_delete("DELETE", "/c/memories/working/m", cluster(&["cluster:admin/opensearch/ml/memory_containers/memory/delete"]))]
#[case::run_out("POST", "/_retention/_execute", cluster(&["cluster:admin/opensearch/ml/memory_containers/retention/execute"]))]
#[case::what_would_run_out("POST", "/_retention/_dry_run", cluster(&["cluster:admin/opensearch/ml/memory_containers/retention_dry_run"]))]
#[case::what_would_run_out_there("POST", "/c/_retention/_dry_run", cluster(&["cluster:admin/opensearch/ml/memory_containers/retention_dry_run"]))]
#[case::unknown("PUT", "/c/memories", cluster(&[UNCLASSIFIED]))]
fn memory_containers_need_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    let path = format!("/_plugins/_ml/memory_containers{path}");
    assert_eq!(classify(method, &path), expected);
}

#[rstest]
#[case::warm_up("GET", "warmup/logs", "cluster:admin/knn_warmup_action")]
#[case::clear_cache("POST", "clear_cache/logs", "cluster:admin/clear_cache_action")]
#[case::stats("GET", "stats", "cluster:admin/knn_stats_action")]
#[case::one_stat_of_nodes("GET", "n1/stats/hit_count", "cluster:admin/knn_stats_action")]
#[case::models("GET", "models/_search", "cluster:admin/knn_search_model_action")]
#[case::search_models("POST", "models/_search", "cluster:admin/knn_search_model_action")]
#[case::model("GET", "models/m", "cluster:admin/knn_get_model_action")]
#[case::remove_model("DELETE", "models/m", "cluster:admin/knn_delete_model_action")]
#[case::unknown("PUT", "models/m", UNCLASSIFIED)]
fn vectors_need_permissions(
    #[case] method: &str,
    #[case] endpoint: &str,
    #[case] action: &'static str,
) {
    let path = format!("/_plugins/_knn/{endpoint}");
    assert_eq!(classify(method, &path), cluster(&[action]));
}

#[rstest]
#[case::without_id("models/_train")]
#[case::with_id("models/m/_train")]
fn training_needs_all_permissions_of_opensearchs_steps(#[case] endpoint: &str) {
    let needed = cluster(&[
        "cluster:admin/knn_training_job_router_action",
        "cluster:admin/knn_training_job_route_decision_info_action",
        "cluster:admin/knn_training_model_action",
    ]);
    let path = format!("/_plugins/_knn/{endpoint}");
    assert_eq!(classify("POST", &path), needed);
}
