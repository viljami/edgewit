//! `/_cluster/deployment` on a cluster of one node: what is under way, and what is refused.
//! `edgewit/tests/cluster/deployments.rs` covers the primaries that move.

use rstest::rstest;
use serde_json::{Value, json};

use crate::call::{ok, refused};

const ALL: &str = "/_cluster/deployment";

async fn drain(id: &str, attributes: Value) -> Value {
    let body = json!({"attributes": attributes}).to_string();
    ok("POST", &format!("{ALL}/{id}/drain"), Some(&body)).await
}

async fn drain_refused(id: &str, attributes: Value) -> (u16, String, String) {
    let body = json!({"attributes": attributes}).to_string();
    refused("POST", &format!("{ALL}/{id}/drain"), Some(&body)).await
}

fn illegal(reason: &str) -> (u16, String, String) {
    let kind = "illegal_argument_exception";
    (400, kind.to_owned(), reason.to_owned())
}

/// One test, because every deployment of a cluster has to name the same attributes. No node has these.
#[tokio::test]
async fn deployments_begin_go_together_and_end() {
    let acknowledged = json!({"acknowledged": true});
    assert_eq!(ok("GET", ALL, None).await, json!({"deployments": {}}));
    let first = json!({"paint": "blue", "size": 1.50});
    assert_eq!(drain("one", first.clone()).await, acknowledged);
    assert_eq!(drain("one", first).await, acknowledged);
    assert_eq!(
        drain("two", json!({"paint": "green", "size": true})).await,
        acknowledged
    );

    let one = json!({"state": "DRAIN", "attributes": {"paint": "blue", "size": "1.5"}});
    let two = json!({"state": "DRAIN", "attributes": {"paint": "green", "size": "true"}});
    let both = json!({"deployments": {"one": one, "two": two}});
    assert_eq!(ok("GET", ALL, None).await, both);
    let state = "/_cluster/state/metadata?filter_path=metadata.deployment";
    assert_eq!(
        ok("GET", state, None).await,
        json!({"metadata": {"deployment": both}})
    );
    let single = ok("GET", &format!("{ALL}/one"), None).await;
    assert_eq!(single, json!({"deployments": {"one": one}}));
    for none in ["three", "*", "one,two"] {
        let shown = ok("GET", &format!("{ALL}/{none}"), None).await;
        assert_eq!(shown, json!({"deployments": {}}), "{none}");
    }

    assert_eq!(
        drain_refused("one", json!({"paint": "red", "size": "1.5"})).await,
        illegal(
            "deployment [one] is not allowed to update targeting attributes to {size=1.5, paint=red}, already targeted {size=1.5, paint=blue}"
        )
    );
    assert_eq!(
        drain_refused("three", json!({"paint": "blue", "size": "9"})).await,
        illegal("deployment [one] already targets attribute paint=blue")
    );
    assert_eq!(
        drain_refused("three", json!({"paint": "red"})).await,
        illegal(
            "deployment attribute keys [paint] must match existing deployment keys [size, paint]"
        )
    );

    for id in ["one", "three", "two"] {
        let path = format!("{ALL}/{id}/FINISH");
        assert_eq!(ok("POST", &path, Some("nothing")).await, acknowledged);
    }
    assert_eq!(ok("GET", ALL, None).await, json!({"deployments": {}}));
}

#[rstest]
#[case::another_action(
    "a/stop",
    "{}",
    "Invalid action [stop], valid actions are [DRAIN, FINISH]"
)]
#[case::an_id_of_the_system(
    "_a/drain",
    r#"{"attributes":{"paint":"blue"}}"#,
    "deployment ID must not start with '_'"
)]
#[case::a_space(
    "a%20b/drain",
    r#"{"attributes":{"paint":"blue"}}"#,
    "deployment ID must not contain whitespace"
)]
#[case::an_empty_value(
    "a/drain",
    r#"{"attributes":{"paint":""}}"#,
    "attribute value for key [paint] must not be empty"
)]
#[case::a_wildcard(
    "a/drain",
    r#"{"attributes":{"paint":"b*"}}"#,
    "attribute value [b*] must not contain '*'"
)]
#[case::a_parameter(
    "a/finish?timeout=1s",
    "",
    "request [/_cluster/deployment/a/finish] contains unrecognized parameter: [timeout]"
)]
#[case::the_managers_timeout(
    "a/finish?cluster_manager_timeout=1s",
    "",
    "request [/_cluster/deployment/a/finish] contains unrecognized parameter: [cluster_manager_timeout]"
)]
#[tokio::test]
async fn a_deployment_is_refused(#[case] path: &str, #[case] body: &str, #[case] reason: &str) {
    let refusal = refused("POST", &format!("{ALL}/{path}"), Some(body)).await;

    assert_eq!(refusal, illegal(reason));
}

#[rstest]
#[case::no_body(None)]
#[case::an_empty_body(Some("{}"))]
#[case::no_attribute(Some(r#"{"attributes":{}}"#))]
#[case::a_text(Some(r#"{"attributes":"blue"}"#))]
#[tokio::test]
async fn a_drain_needs_attributes(#[case] body: Option<&str>) {
    // The attributes are asked for before the id is looked at.
    let refusal = refused("POST", &format!("{ALL}/_a/drain"), body).await;

    let kind = "action_request_validation_exception";
    let reason = "Validation Failed: 1: attributes are required for DRAIN state;";
    assert_eq!(refusal, (400, kind.to_owned(), reason.to_owned()));
}

#[tokio::test]
async fn the_list_takes_no_parameters() {
    let refusal = refused("GET", &format!("{ALL}?cluster_manager_timeout=1s"), None).await;

    assert_eq!(
        refusal,
        illegal(
            "request [/_cluster/deployment] contains unrecognized parameter: [cluster_manager_timeout]"
        )
    );
}
