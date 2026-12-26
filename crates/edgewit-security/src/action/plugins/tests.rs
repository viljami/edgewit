//! Which permissions the endpoints of plugins need.

use rstest::rstest;

use super::super::{
    Access, classify,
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
    assert_eq!(classify(method, &path), cluster(&[super::UNCLASSIFIED]));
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
