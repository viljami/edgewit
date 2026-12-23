//! Monitors in a cluster (ADR 0195): any node takes them, the manager runs them, and each sees what its user may.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const MONITORS: &str = "/_plugins/_alerting/monitors";

/// Counts what it finds in `people`, every second.
fn counts() -> Value {
    json!({
        "name": "people",
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"search": {"indices": ["people"], "query": {"query": {"match_all": {}}}}}],
        "triggers": [{
            "id": "T",
            "name": "three",
            "condition": {"script": {"source": "ctx.results[0].hits.total.value == 3"}},
        }],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_sees_what_the_user_who_wrote_it_may_see() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;

    let monitor = counts().to_string();
    cluster.auth = Some(secured::login("kirk"));
    let (status, made) = cluster
        .call(follower, Method::POST, MONITORS, Some(&monitor))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    // Three of the six documents are kirk's. The alert is found from every node.
    let id = made["_id"].as_str().expect("an id");
    let alerts = format!("{MONITORS}/alerts?monitorId={id}");
    for at in 0..cluster.nodes.len() {
        let is_active = |found: &Value| found["alerts"][0]["state"] == "ACTIVE";
        cluster.wait(at, &alerts, is_active).await;
    }

    let execute = format!("{MONITORS}/{id}/_execute?dryrun=true");
    let (_, ran) = cluster.call(follower, Method::POST, &execute, None).await;
    let source = &ran["input_results"]["results"][0]["hits"]["hits"][0]["_source"];
    assert_eq!(
        (&source["owner"], source.get("ssn")),
        (&json!("kirk"), None),
        "{ran}"
    );

    // The admin sees all six, so the condition does not hold for the admin.
    cluster.auth = Some(secured::login("admin"));
    let (_, ran) = cluster.call(follower, Method::POST, &execute, None).await;
    assert_eq!(ran["trigger_results"]["T"]["triggered"], false, "{ran}");

    // Somebody who may write monitors but not read the index is refused.
    cluster.auth = Some(secured::login("uhura"));
    let (status, answer) = cluster
        .call(follower, Method::POST, MONITORS, Some(&monitor))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        answer.to_string().contains("indices:data/read/search"),
        "{answer}"
    );
}
