//! `/_cluster/decommission/awareness` on a cluster of one node without awareness attributes: what is refused, and what
//! is said when nothing is out of service. `edgewit/tests/cluster/decommission.rs` covers a zone that goes and comes
//! back, which takes several nodes.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-decommission/>

use rstest::rstest;
use serde_json::json;

use crate::call::{call, ok, refused};

#[rstest]
#[case::an_attribute_outside_the_settings(
    "",
    "decommissioning_failed_exception",
    "[DecommissionAttribute{attributeName='zone', attributeValue='c'}] invalid awareness attribute requested for decommissioning"
)]
#[case::a_delay_without_a_unit(
    "?delay_timeout=x",
    "illegal_argument_exception",
    "failed to parse setting [delay_timeout] with value [x] as a time value: unit is missing or unrecognized"
)]
#[case::a_delay_and_none(
    "?no_delay=true&delay_timeout=5s",
    "action_request_validation_exception",
    "Validation Failed: 1: Invalid decommission request. no_delay is true and delay_timeout is set to 5] Seconds;"
)]
#[case::an_unknown_parameter(
    "?x=1",
    "illegal_argument_exception",
    "request [/_cluster/decommission/awareness/zone/c] contains unrecognized parameter: [x]"
)]
#[tokio::test]
async fn a_zone_does_not_go(#[case] query: &str, #[case] kind: &str, #[case] reason: &str) {
    let path = format!("/_cluster/decommission/awareness/zone/c{query}");
    let refusal = refused("PUT", &path, None).await;
    assert_eq!(refusal, (400, kind.to_owned(), reason.to_owned()));
}

#[tokio::test]
async fn nothing_is_out_of_service() {
    let status = ok("GET", "/_cluster/decommission/awareness/zone/_status", None).await;
    assert_eq!(status, json!({}));
    let back = ok("DELETE", "/_cluster/decommission/awareness", None).await;
    assert_eq!(back, json!({"acknowledged": true}));
}

#[rstest]
#[case::post("POST", "/_cluster/decommission/awareness/zone/c")]
#[case::get("GET", "/_cluster/decommission/awareness")]
#[tokio::test]
async fn another_method_is_refused(#[case] method: &str, #[case] path: &str) {
    let (status, _) = call(method, path, None).await;
    assert_eq!(status.as_u16(), 405);
}
