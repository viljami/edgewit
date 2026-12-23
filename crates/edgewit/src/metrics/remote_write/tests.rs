use axum::http::{HeaderMap, StatusCode, header::CONTENT_TYPE};
use rstest::rstest;

use super::{answer, is_version_1};
use crate::metrics::Refusal;

#[rstest]
#[case("application/x-protobuf", true)]
#[case("application/x-protobuf;proto=prometheus.WriteRequest", true)]
#[case("Application/X-Protobuf; charset=utf-8", true)]
#[case("application/x-protobuf;proto=io.prometheus.write.v2.Request", false)]
#[case("application/json", false)]
#[case("", false)]
fn the_type_says_the_version(#[case] written: &str, #[case] one: bool) {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, written.parse().unwrap());
    assert_eq!(is_version_1(&headers), one);
    assert!(!is_version_1(&HeaderMap::new()));
}

/// A Prometheus drops what is answered with a 429, and sends again what is answered with a 503.
#[rstest]
#[case(StatusCode::TOO_MANY_REQUESTS, StatusCode::SERVICE_UNAVAILABLE)]
#[case(StatusCode::SERVICE_UNAVAILABLE, StatusCode::SERVICE_UNAVAILABLE)]
#[case(StatusCode::FORBIDDEN, StatusCode::FORBIDDEN)]
fn a_busy_node_is_asked_again(#[case] refused: StatusCode, #[case] answered: StatusCode) {
    assert_eq!(answer(Err(Refusal::new(refused, "why"))).status(), answered);
}
