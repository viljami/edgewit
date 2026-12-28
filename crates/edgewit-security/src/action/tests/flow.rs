//! Workflows that set things up.

use rstest::rstest;

use super::{Access, UNCLASSIFIED, classify, cluster};

#[rstest]
#[case::create("POST", "", "workflow/create")]
#[case::update("PUT", "/w", "workflow/create")]
#[case::get("GET", "/w", "workflow/get")]
#[case::delete("DELETE", "/w", "workflow/delete")]
#[case::status("GET", "/w/_status", "workflow_state/get")]
#[case::provision("POST", "/w/_provision", "workflow/provision")]
#[case::deprovision("POST", "/w/_deprovision", "workflow/deprovision")]
#[case::steps("GET", "/_steps", "workflow_step/get")]
#[case::search("GET", "/_search", "workflow/search")]
#[case::search_by_post("POST", "/_search", "workflow/search")]
#[case::search_states("GET", "/state/_search", "workflow_state/search")]
#[case::search_states_by_post("POST", "/state/_search", "workflow_state/search")]
fn workflows_need_permissions(#[case] method: &str, #[case] path: &str, #[case] action: &str) {
    let path = format!("/_plugins/_flow_framework/workflow{path}");
    let action = format!("cluster:admin/opensearch/flow_framework/{action}");
    let Access::Check(required) = classify(method, &path) else {
        panic!("{path} needs no permission");
    };
    assert_eq!(required.cluster, [action.as_str()]);
}

#[rstest]
#[case("PATCH", "/workflow/w")]
#[case("GET", "/other")]
fn nobody_is_let_into_anything_else(#[case] method: &str, #[case] path: &str) {
    let path = format!("/_plugins/_flow_framework{path}");
    assert_eq!(classify(method, &path), cluster(&[UNCLASSIFIED]));
}
