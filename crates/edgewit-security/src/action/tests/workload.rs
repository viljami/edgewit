//! Workload management.

use rstest::rstest;

use super::{Access, classify};

#[rstest]
#[case::groups(
    "GET",
    "/_wlm/workload_group",
    "admin/opensearch/wlm/workload_group/_get"
)]
#[case::group(
    "GET",
    "/_wlm/workload_group/g",
    "admin/opensearch/wlm/workload_group/_get"
)]
#[case::create(
    "PUT",
    "/_wlm/workload_group",
    "admin/opensearch/wlm/workload_group/_create"
)]
#[case::create_by_post(
    "POST",
    "/_wlm/workload_group",
    "admin/opensearch/wlm/workload_group/_create"
)]
#[case::update(
    "PUT",
    "/_wlm/workload_group/g",
    "admin/opensearch/wlm/workload_group/_update"
)]
#[case::delete(
    "DELETE",
    "/_wlm/workload_group/g",
    "admin/opensearch/wlm/workload_group/_delete"
)]
#[case::rules("GET", "/_rules/workload_group", "admin/opensearch/rule/_get")]
#[case::rule("GET", "/_rules/workload_group/r", "admin/opensearch/rule/_get")]
#[case::create_rule("PUT", "/_rules/workload_group", "admin/opensearch/rule/_create")]
#[case::update_rule("PUT", "/_rules/workload_group/r", "admin/opensearch/rule/_update")]
#[case::delete_rule("DELETE", "/_rules/workload_group/r", "admin/opensearch/rule/_delete")]
#[case::stats("GET", "/_wlm/stats", "monitor/wlm/stats")]
#[case::stats_of_group("GET", "/_wlm/stats/g", "monitor/wlm/stats")]
#[case::stats_of_node("GET", "/_wlm/n/stats/g", "monitor/wlm/stats")]
#[case::table("GET", "/_list/wlm_stats", "monitor/wlm/stats")]
#[case::table_of_node("GET", "/_list/wlm_stats/n/stats/g", "monitor/wlm/stats")]
#[case::top(
    "GET",
    "/_insights/top_queries",
    "admin/opensearch/insights/top_queries"
)]
#[case::top_of_node(
    "GET",
    "/_insights/top_queries/n",
    "admin/opensearch/insights/top_queries"
)]
#[case::live(
    "GET",
    "/_insights/live_queries",
    "admin/opensearch/insights/live_queries"
)]
#[case::health(
    "GET",
    "/_insights/health_stats",
    "admin/opensearch/insights/health_stats"
)]
#[case::insights_settings("GET", "/_insights/settings", "admin/opensearch/insights/settings/get")]
#[case::insights_settings_of_metric(
    "GET",
    "/_insights/settings/cpu",
    "admin/opensearch/insights/settings/get"
)]
#[case::set_insights(
    "PUT",
    "/_insights/settings",
    "admin/opensearch/insights/settings/update"
)]
fn a_request_on_workload_groups_or_rules_has_an_action(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &str,
) {
    let Access::Check(required) = classify(method, path) else {
        panic!("{path}");
    };
    assert_eq!(required.cluster, [format!("cluster:{action}")]);
}
