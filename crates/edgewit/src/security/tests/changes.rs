//! The change feed (ADR 0074) is the index action `indices:data/read/changes`, which OpenSearch's `read` grants.

use axum::http::StatusCode;

use super::{as_user, fixture, indices, reason};

#[tokio::test]
async fn the_change_feed_needs_read_on_its_index() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("reader");

    fixture
        .server
        .get("/_edgewit/logs-a/_changes")
        .add_header(name.clone(), value.clone())
        .await
        .assert_status_ok();
    let denied = fixture
        .server
        .get("/_edgewit/secret/_changes")
        .add_header(name, value)
        .await;

    denied.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        reason(&denied),
        "no permissions for [indices:data/read/changes] and User [name=reader, backend_roles=[], requestedTenant=null]"
    );
}
