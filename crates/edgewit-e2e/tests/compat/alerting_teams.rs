//! Monitors of a team (ADR 0451), as far as a server without security shows them: there, nobody has backend roles.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    alerting::created,
    call::{ok, refused},
    index::{delete_index_quietly, unique_name},
};

const MONITORS: &str = "/_plugins/_alerting/monitors";

/// A monitor over a new index, shared with `roles`: the id of the monitor and the name of the index.
async fn shared_with(roles: Value) -> (String, String) {
    let index = unique_name("teams");
    ok("PUT", &format!("/{index}"), None).await;
    let monitor = json!({
        "type": "monitor", "name": index, "enabled": false, "rbac_roles": roles,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": [index], "query": {"size": 0}}}],
        "triggers": [],
    });
    let made = created("POST", MONITORS, &monitor).await;
    assert_eq!(made["monitor"].get("rbac_roles"), None);
    (made["_id"].as_str().expect("an id").to_owned(), index)
}

#[rstest]
#[case::some(json!(["web"]))]
#[case::none(json!([]))]
#[case::unsaid(Value::Null)]
#[tokio::test]
async fn backend_roles_share_a_monitor_without_being_shown(#[case] roles: Value) {
    let (id, index) = shared_with(roles).await;

    let shown = ok("GET", &format!("{MONITORS}/{id}"), None).await;

    assert_eq!(shown["monitor"]["name"], index.as_str());
    assert_eq!(shown["monitor"].get("rbac_roles"), None);
    ok("DELETE", &format!("{MONITORS}/{id}"), None).await;
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn alerts_of_a_monitor_that_is_not_there_cannot_be_acknowledged() {
    // So that OpenSearch has an index of monitors to look in.
    let (id, index) = shared_with(Value::Null).await;

    let path = format!("{MONITORS}/no-such-monitor/_acknowledge/alerts");
    let answer = refused("POST", &path, Some(r#"{"alerts": ["x"]}"#)).await;

    ok("DELETE", &format!("{MONITORS}/{id}"), None).await;
    delete_index_quietly(&index).await;
    let reason = "No monitor found with id [no-such-monitor]";
    let expected = (500, "alerting_exception".to_owned(), reason.to_owned());
    assert_eq!(answer, expected);
}
