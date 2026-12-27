//! How often models are called (ADR 0373), with the answers of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    MODELS,
    setup::{App, app, reason},
};

const CONTROLLER: &str = "/_plugins/_ml/controllers/m";

fn users(limit: &str) -> Value {
    json!({"user_rate_limiter": {"ada": {"limit": limit, "unit": "HOURS"}}})
}

#[rstest]
#[tokio::test]
async fn a_controller_is_made_changed_and_removed(#[future(awt)] app: App) {
    app.model().await;
    let made = app.done(&format!("POST {CONTROLLER}"), users("1")).await;
    assert_eq!(made, json!({"model_id": "m", "status": "CREATED"}));
    let shown = app.seen(&format!("{MODELS}/m")).await;
    assert_eq!(shown["is_controller_enabled"], true);
    let changed = app.done(&format!("PUT {CONTROLLER}"), users("2")).await;
    assert_eq!(changed["result"], "updated");
    let mut wanted = users("2");
    wanted["model_id"] = json!("m");
    assert_eq!(app.seen(CONTROLLER).await, wanted);
    let (status, gone) = app.call(&format!("DELETE {CONTROLLER}"), None).await;
    assert_eq!((status, &gone["result"]), (200, &json!("deleted")));
    let (status, _) = app.call(&format!("GET {CONTROLLER}"), None).await;
    assert_eq!(status, 404);
}

#[rstest]
#[tokio::test]
async fn a_controller_outlives_a_restart(#[future(awt)] mut app: App) {
    app.model().await;
    app.done(&format!("POST {CONTROLLER}"), users("1")).await;
    app.server = crate::serve(&app.data);
    let kept = app.seen(CONTROLLER).await;
    assert_eq!(kept["user_rate_limiter"]["ada"]["limit"], "1");
}

#[rstest]
#[case::new("POST", "Create model controller request has empty body")]
#[case::changed("PUT", "Update model controller request has empty body")]
#[tokio::test]
async fn a_controller_needs_a_body(
    #[future(awt)] app: App,
    #[case] method: &str,
    #[case] why: &str,
) {
    let (status, answer) = app.call(&format!("{method} {CONTROLLER}"), None).await;
    assert_eq!((status, reason(&answer)), (400, why));
}

#[rstest]
#[tokio::test]
async fn nobody_changes_controllers_while_they_are_off(#[future(awt)] app: App) {
    app.model().await;
    let settings = json!({"transient": {"plugins.ml_commons.controller_enabled": false}});
    app.done("PUT /_cluster/settings", settings).await;
    for method in ["GET", "POST", "PUT", "DELETE"] {
        let (status, answer) = app
            .call(&format!("{method} {CONTROLLER}"), Some(users("1")))
            .await;
        assert_eq!(
            (status, &answer["error"]["type"]),
            (500, &json!("illegal_state_exception")),
            "{method}"
        );
        assert!(reason(&answer).contains("plugins.ml_commons.controller_enabled"));
    }
}

#[rstest]
#[tokio::test]
async fn a_model_is_called_as_often_as_its_limit_lets(#[future(awt)] app: App) {
    app.model().await;
    let one = format!("{MODELS}/m");
    let limit = json!({"rate_limiter": {"limit": "2", "unit": "DAYS"}});
    app.done(&format!("PUT {one}"), limit.clone()).await;
    let shown = app.seen(&one).await;
    assert_eq!(shown["rate_limiter"], limit["rate_limiter"]);
    let predict = format!("POST {one}/_predict");
    let input = json!({"parameters": {"input": ["a"]}});
    app.done(&predict, input.clone()).await;
    app.done(&predict, input.clone()).await;
    let (status, answer) = app.call(&predict, Some(input.clone())).await;
    let why = "Request is throttled at model level.";
    assert_eq!((status, reason(&answer)), (429, why));
    assert_eq!(app.heard.lock().expect("a lock").len(), 2);
    // Another limit begins anew.
    let more = json!({"rate_limiter": {"limit": "3"}});
    app.done(&format!("PUT {one}"), more).await;
    app.done(&predict, input).await;
}
