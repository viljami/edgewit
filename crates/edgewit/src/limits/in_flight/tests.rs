use axum::http::Method;
use rstest::rstest;

use super::is_always_let_in;

#[rstest]
#[case::name("GET /")]
#[case::health("GET /_cluster/health/logs")]
#[case::state("GET /_cluster/state/metadata")]
#[case::settings("GET /_cluster/settings")]
#[case::new_settings("PUT /_cluster/settings")]
#[case::node("GET /_nodes/n1/stats/breaker")]
#[case::every_node("GET /_nodes")]
#[case::statistics("GET /logs/_stats/docs")]
#[case::every_statistic("GET /_stats")]
#[case::tasks("GET /_tasks")]
#[case::cancel("POST /_tasks/a:1/_cancel")]
#[case::cache("POST /logs/_cache/clear")]
#[case::manager("GET /_cat/cluster_manager")]
#[case::remote("GET /_remote/info")]
fn is_let_in(#[case] request: &str) {
    assert!(asked(request));
}

#[rstest]
#[case::search("POST /_search")]
#[case::document("GET /logs/_doc/1")]
#[case::index("PUT /logs")]
#[case::reroute("POST /_cluster/reroute")]
#[case::one_task("GET /_tasks/a:1")]
#[case::table("GET /_cat/indices")]
#[case::write_statistics("PUT /_stats")]
fn can_be_refused(#[case] request: &str) {
    assert!(!asked(request));
}

fn asked(request: &str) -> bool {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    is_always_let_in(&method.parse::<Method>().expect("a method"), path)
}
