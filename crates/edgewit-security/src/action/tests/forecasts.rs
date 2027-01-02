//! What the requests of forecasting need.

use rstest::rstest;

use super::{classify, cluster};

#[rstest]
#[case::write(
    "POST",
    "/forecasters",
    "cluster:admin/plugin/forecast/forecaster/write"
)]
#[case::replace(
    "PUT",
    "/forecasters/a",
    "cluster:admin/plugin/forecast/forecaster/write"
)]
#[case::get(
    "GET",
    "/forecasters/a",
    "cluster:admin/plugin/forecast/forecasters/get"
)]
#[case::delete(
    "DELETE",
    "/forecasters/a",
    "cluster:admin/plugin/forecast/forecaster/delete"
)]
#[case::count(
    "GET",
    "/forecasters/count",
    "cluster:admin/plugin/forecast/forecaster/info"
)]
#[case::matches(
    "GET",
    "/forecasters/match",
    "cluster:admin/plugin/forecast/forecaster/info"
)]
#[case::search(
    "POST",
    "/forecasters/_search",
    "cluster:admin/plugin/forecast/forecasters/search"
)]
#[case::tasks(
    "GET",
    "/forecasters/tasks/_search",
    "cluster:admin/plugin/forecast/tasks/search"
)]
#[case::validate(
    "POST",
    "/forecasters/_validate",
    "cluster:admin/plugin/forecast/forecaster/validate"
)]
#[case::validate_model(
    "POST",
    "/forecasters/_validate/model",
    "cluster:admin/plugin/forecast/forecaster/validate"
)]
#[case::suggest(
    "POST",
    "/forecasters/_suggest/horizon",
    "cluster:admin/plugin/forecast/forecaster/suggest"
)]
#[case::start(
    "POST",
    "/forecasters/a/_start",
    "cluster:admin/plugin/forecast/forecaster/jobmanagement"
)]
#[case::stop(
    "POST",
    "/forecasters/a/_stop",
    "cluster:admin/plugin/forecast/forecaster/jobmanagement"
)]
#[case::run_once(
    "POST",
    "/forecasters/a/_run_once",
    "cluster:admin/plugin/forecast/forecaster/runOnce"
)]
#[case::profile(
    "GET",
    "/forecasters/a/_profile",
    "cluster:admin/plugin/forecast/forecasters/get"
)]
#[case::profile_part(
    "POST",
    "/forecasters/a/_profile/models",
    "cluster:admin/plugin/forecast/forecasters/get"
)]
#[case::top(
    "POST",
    "/forecasters/a/results/_topForecasts",
    "cluster:admin/plugin/forecast/result/topForecasts"
)]
#[case::stats("GET", "/stats", "cluster:admin/plugin/forecast/forecaster/stats")]
#[case::stats_of_a_node(
    "GET",
    "/n/stats/model_count",
    "cluster:admin/plugin/forecast/forecaster/stats"
)]
fn a_request_needs_the_permission_of_the_plugin(
    #[case] method: &str,
    #[case] path: &str,
    #[case] action: &'static str,
) {
    let path = format!("/_plugins/_forecast{path}");
    assert_eq!(classify(method, &path), cluster(&[action]));
}
