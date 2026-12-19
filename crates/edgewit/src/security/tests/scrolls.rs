//! A scroll belongs to the user who opened it, as OpenSearch's security plugin has it: another user, even one allowed
//! to scroll, can neither read its pages nor free it.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{as_user, fixture, indices, reason};

#[rstest]
#[case::index_path("/secret/_search?scroll=1m", false)]
#[case::every_index("/_search?scroll=1m", false)]
#[case::freeing_all("/secret/_search?scroll=1m", true)]
#[tokio::test]
async fn another_user_cannot_continue_or_free_a_scroll(#[case] open: &str, #[case] all: bool) {
    let fixture = fixture();
    let server = &fixture.server;
    indices(server).await;
    let (name, value) = as_user("admin");
    server
        .put("/secret/_doc/1?refresh=true")
        .add_header(name.clone(), value.clone())
        .json(&json!({"msg": "only for admin"}))
        .await
        .assert_status(StatusCode::CREATED);
    let opened: Value = server
        .post(open)
        .add_header(name.clone(), value.clone())
        .json(&json!({"size": 1}))
        .await
        .json();
    let id = opened["_scroll_id"].as_str().expect("scroll id").to_owned();
    let (thief, password) = as_user("writer");

    let stolen = server
        .post("/_search/scroll")
        .add_header(thief.clone(), password.clone())
        .json(&json!({"scroll_id": id}))
        .await;
    let target = if all { "_all" } else { id.as_str() };
    let freed: Value = server
        .delete(&format!("/_search/scroll/{target}"))
        .add_header(thief, password)
        .await
        .json();
    let own = server
        .post("/_search/scroll")
        .add_header(name, value)
        .json(&json!({"scroll_id": id}))
        .await;

    stolen.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        stolen.json::<Value>()["error"]["type"],
        "security_exception"
    );
    assert_eq!(reason(&stolen), "Wrong user in reader context");
    assert_eq!(freed, json!({"succeeded": true, "num_freed": 0}));
    own.assert_status_ok();
}
