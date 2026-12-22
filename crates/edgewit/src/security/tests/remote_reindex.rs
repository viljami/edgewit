//! `_reindex` with `source.remote` (ADR 0136): the source belongs to another cluster, which checks its own login, so
//! only the right to write the destination counts here, as in OpenSearch.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{as_user, fixture, indices, reason};

#[rstest]
#[case::local_source(false, "logs-1", "no permissions for [indices:data/read/search]")]
#[case::remote_source(
    true,
    "logs-1",
    "[h.example:9200] not allowlisted in reindex.remote.allowlist"
)]
#[case::denied_destination(true, "secret", "no permissions for [indices:data/write/index]")]
#[tokio::test]
async fn a_remote_source_needs_no_right_here(
    #[case] remote: bool,
    #[case] dest: &str,
    #[case] expected: &str,
) {
    let fixture = fixture();
    indices(&fixture.server).await;
    let mut body = json!({"source": {"index": "secret"}, "dest": {"index": dest}});
    if remote {
        body["source"]["remote"] = json!({"host": "http://h.example:9200"});
    }
    let (name, value) = as_user("writer");
    let response = fixture
        .server
        .post("/_reindex")
        .add_header(name, value)
        .json(&body)
        .await;
    assert!(
        reason(&response).starts_with(expected),
        "{}",
        response.json::<Value>()
    );
    let refused = if expected.starts_with("no permissions") {
        StatusCode::FORBIDDEN
    } else {
        StatusCode::BAD_REQUEST
    };
    response.assert_status(refused);
}
