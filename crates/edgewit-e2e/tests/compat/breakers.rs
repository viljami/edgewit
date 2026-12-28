//! The circuit breakers, which refuse a request before it takes more memory than there is.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/circuit-breaker/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    cluster_settings::{lock, set},
};

const LIMIT: &str = "network.breaker.inflight_requests.limit";

/// Other tests send small bodies meanwhile, so the limit is one that only this body passes.
#[tokio::test]
async fn a_body_past_the_limit_is_refused() {
    let _alone = lock().await;
    set(LIMIT, &json!("40mb")).await;
    let length = 21 << 20;
    let query = r#"{"query":{"match_none":{}}"#;
    let body = format!("{query}{}}}", " ".repeat(length - query.len() - 1));
    let (status, answer) = call("POST", "/_search", Some(&body)).await;
    let on_node = ok("GET", "/_nodes/stats/breaker?human", None).await;
    set(LIMIT, &Value::Null).await;

    let error = &answer["error"];
    let reason = error["reason"].as_str().expect("a reason");
    let (start, end) = reason.split_once('/').expect("a number of bytes");
    assert_eq!(status, 429);
    let start = start
        .strip_prefix("[in_flight_requests] Data too large, data for [<http_request>] would be [");
    // What other tests send counts too.
    let wanted: u64 = start.expect("the breaker").parse().expect("a number");
    assert!((44_040_192..46_000_000).contains(&wanted), "{reason}");
    assert!(
        end.ends_with("mb], which is larger than the limit of [41943040/40mb]"),
        "{reason}"
    );
    assert_eq!(error["type"], "circuit_breaking_exception");
    assert_eq!(error["bytes_wanted"], wanted);
    assert_eq!(error["bytes_limit"], 41_943_040);
    assert_eq!(error["durability"], "TRANSIENT");

    let nodes = on_node["nodes"].as_object().expect("nodes");
    let breakers = &nodes.values().next().expect("a node")["breakers"];
    let shown = &breakers["in_flight_requests"];
    assert_eq!(shown["limit_size_in_bytes"], 41_943_040);
    assert_eq!(shown["limit_size"], "40mb");
    assert_eq!(shown["overhead"], 2.0);
    assert!(shown["tripped"].as_u64() >= Some(1), "{shown}");
    assert_eq!(breakers["fielddata"]["overhead"], 1.03);
    assert_eq!(breakers["request"]["overhead"], 1.0);
    assert_eq!(breakers["parent"]["overhead"], 1.0);
}

#[rstest]
#[case::word(LIMIT, json!("x"), "failed to parse setting [{}] with value [x] as a size in bytes: unit is missing or unrecognized")]
#[case::no_unit("indices.breaker.total.limit", json!("10"), "failed to parse setting [{}] with value [10] as a size in bytes: unit is missing or unrecognized")]
#[case::more_than_all("indices.breaker.fielddata.limit", json!("200%"), "percentage should be in [0-100], got [200]")]
#[case::negative("indices.breaker.request.limit", json!("-5%"), "percentage should be in [0-100], got [-5]")]
#[case::less_than_nothing("network.breaker.inflight_requests.overhead", json!(-1), "Failed to parse value [-1] for setting [{}] must be >= 0.0")]
#[case::no_number("indices.breaker.request.overhead", json!("x"), "Failed to parse value [x] for setting [{}]")]
#[tokio::test]
async fn a_limit_cannot_be(#[case] name: &str, #[case] value: Value, #[case] reason: &str) {
    let body = json!({"transient": {name: value}}).to_string();
    let answer = refused("PUT", "/_cluster/settings", Some(&body)).await;
    let expected = "illegal_argument_exception".to_owned();
    assert_eq!(answer, (400, expected, reason.replace("{}", name)));
}
