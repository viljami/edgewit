//! `/_cluster/routing/awareness/{attribute}/weights` and the awareness level of the health, on a cluster of one node
//! without awareness attributes: what is refused. `edgewit/tests/cluster/weighted.rs` covers searches that follow
//! weights, which take several nodes.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-awareness/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::call::{call, ok, refused};

const WEIGHTS: &str = "/_cluster/routing/awareness/zone/weights";

#[rstest]
#[case::another_attribute(
    r#"{"weights": {"a": "1"}, "_version": -1}"#,
    "action_request_validation_exception",
    "Validation Failed: 1: invalid awareness attribute zone requested for weighted routing;"
)]
#[case::neither(
    r#"{"weights": {}}"#,
    "action_request_validation_exception",
    "Validation Failed: 1: Weights are missing;2: Version is missing;"
)]
#[case::more_than_half_away(
    r#"{"weights": {"a": "0", "b": "0", "c": "0"}, "_version": -1}"#,
    "action_request_validation_exception",
    "Validation Failed: 1: There are too many attribute values [{a=0.0, b=0.0, c=0.0}] given zero weight [3]. Maximum expected number of routing weights having zero weight is [1];"
)]
#[case::nothing("{}", "parse_exception", "Empty request body")]
#[case::weights_that_are_no_object(
    r#"{"weights": 5, "_version": 1}"#,
    "parse_exception",
    "failed to parse weighted routing request object  [weights], expected object"
)]
#[case::a_weight_that_is_a_number(
    r#"{"weights": {"a": 1}, "_version": 1}"#,
    "parse_exception",
    "failed to parse weighted routing request attribute [null], unknown type"
)]
#[case::a_weight_that_is_no_number(
    r#"{"weights": {"a": "x"}, "_version": 1}"#,
    "number_format_exception",
    "For input string: \"x\""
)]
#[case::a_version_in_a_string(
    r#"{"weights": {"a": "1"}, "_version": "1"}"#,
    "parse_exception",
    "failed to parse weighted routing request [zone], unknown type"
)]
#[tokio::test]
async fn weights_are_refused(#[case] body: &str, #[case] kind: &str, #[case] reason: &str) {
    let refusal = refused("PUT", WEIGHTS, Some(body)).await;
    assert_eq!(refusal, (400, kind.to_owned(), reason.to_owned()));
}

#[tokio::test]
async fn an_attribute_outside_the_settings_has_no_weights() {
    let refusal = refused("GET", WEIGHTS, None).await;
    let reason =
        "Validation Failed: 1: invalid awareness attribute zone requested for weighted routing;";
    assert_eq!(refusal.2, reason);
}

#[rstest]
#[case::without_a_version(
    None,
    409,
    "unsupported_weighted_routing_state_exception",
    "requested version is -2 but cluster weighted routing metadata is at a different version -1 "
)]
#[case::without_weights(
    Some(r#"{"_version": -1}"#),
    404,
    "resource_not_found_exception",
    "weighted routing metadata does not have weights set for awareness attribute zone"
)]
#[case::another_key(
    Some(r#"{"x": 5}"#),
    400,
    "parse_exception",
    "failed to parse delete weighted routing request body [x], unknown type"
)]
#[tokio::test]
async fn a_delete_is_refused(
    #[case] body: Option<&str>,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let refusal = refused("DELETE", WEIGHTS, body).await;
    assert_eq!(refusal, (status, kind.to_owned(), reason.to_owned()));
}

#[tokio::test]
async fn a_method_the_weights_do_not_take_is_refused() {
    let (status, _) = call("POST", WEIGHTS, Some("{}")).await;
    assert_eq!(status.as_u16(), 405);
}

#[rstest]
#[case::without_the_level(
    "/_cluster/health?awareness_attribute=zone",
    "Validation Failed: 1: level=awareness_attributes is required with awareness_attribute parameter;"
)]
#[case::of_an_index(
    "/_cluster/health/nope?level=awareness_attributes",
    "Validation Failed: 1: awareness_attribute is not a supported parameter with index health;"
)]
#[tokio::test]
async fn an_awareness_health_is_refused(#[case] path: &str, #[case] reason: &str) {
    let refusal = refused("GET", path, None).await;
    let kind = "action_request_validation_exception";
    assert_eq!(refusal, (400, kind.to_owned(), reason.to_owned()));
}

#[rstest]
#[case::none("", json!({}))]
#[case::one_no_node_has("&awareness_attribute=rack", json!({"rack": {}}))]
#[tokio::test]
async fn health_shows_the_awareness_attributes(#[case] more: &str, #[case] shown: Value) {
    let path = format!("/_cluster/health?level=awareness_attributes{more}");
    let health = ok("GET", &path, None).await;
    assert_eq!(health["awareness_attributes"], shown, "{health}");
}

#[tokio::test]
async fn statistics_count_the_searches_read_despite_the_weights() {
    let stats = ok("GET", "/_nodes/stats/weighted_routing", None).await;
    let node = stats["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().next());
    let expected = json!({"stats": {"fail_open_count": 0}});
    assert_eq!(node.expect("a node")["weighted_routing"], expected);
}

#[rstest]
#[case::no_number(
    "cluster.routing.weighted.default_weight",
    json!("x"),
    "Failed to parse value [x] for setting [cluster.routing.weighted.default_weight]"
)]
#[case::less_than_one(
    "cluster.routing.weighted.default_weight",
    json!(0.9),
    "Failed to parse value [0.9] for setting [cluster.routing.weighted.default_weight] must be >= 1.0"
)]
#[case::no_boolean(
    "cluster.routing.weighted.fail_open",
    json!("x"),
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn a_setting_is_refused(#[case] name: &str, #[case] value: Value, #[case] reason: &str) {
    let body = json!({"transient": {name: value}}).to_string();
    let refusal = refused("PUT", "/_cluster/settings", Some(&body)).await;
    let kind = "illegal_argument_exception";
    assert_eq!(refusal, (400, kind.to_owned(), reason.to_owned()));
}

#[tokio::test]
async fn the_settings_have_opensearchs_defaults() {
    let path = "/_cluster/settings?include_defaults=true&flat_settings=true";
    let settings = ok("GET", path, None).await;
    for (name, value) in [
        ("cluster.routing.ignore_weighted_routing", "false"),
        ("cluster.routing.weighted.default_weight", "1.0"),
        ("cluster.routing.weighted.fail_open", "true"),
        ("cluster.routing.weighted.strict", "true"),
    ] {
        assert_eq!(settings["defaults"][name], value, "{name}");
    }
}
