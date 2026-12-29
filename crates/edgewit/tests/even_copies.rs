//! `cluster.routing.allocation.awareness.balance` (ADR 0458) of a whole server: an index must have as many copies in
//! each zone. The setting is the process's, so this file holds one test and runs alone.
//! Compared by hand with OpenSearch 3.10.1; on a server other tests use it would refuse their indices.

mod common;

use common::server;
use serde_json::{Value, json};

const COPIES: &str = "Validation Failed: 1: expected total copies needs to be a multiple of total awareness attributes \
                      [3];";
const MOST: &str = "Validation Failed: 1: expected max cap on auto expand to be a multiple of total awareness \
                    attributes [3];";

#[tokio::test]
async fn copies_are_a_multiple_of_the_zones() {
    let server = server();
    let ok = |path: &'static str, body: Value| {
        let sent = server.put(path).json(&body);
        async move {
            sent.await.assert_status_ok();
        }
    };
    let refused = |path: &'static str, body: Value| {
        let sent = server.put(path).json(&body);
        async move {
            let answer = sent.await;
            answer.assert_status_bad_request();
            let error = &answer.json::<Value>()["error"];
            let text = |name: &str| error[name].as_str().unwrap_or_default().to_owned();
            (text("type"), text("reason"))
        }
    };
    ok("/before", json!({})).await;
    let prefix = "cluster.routing.allocation.awareness";
    let zones = json!({"transient": {
        (format!("{prefix}.attributes")): "rack,zone",
        (format!("{prefix}.force.zone.values")): "a,b,c",
        (format!("{prefix}.balance")): true,
    }});
    ok("/_cluster/settings", zones).await;

    let validation = |reason: &str| ("validation_exception".to_owned(), reason.to_owned());
    let two = json!({"number_of_replicas": 1});
    let up_to_two = json!({"auto_expand_replicas": "0-1"});
    let three = json!({"number_of_replicas": 2});
    assert_eq!(refused("/logs", json!({})).await, validation(COPIES));
    let body = json!({"settings": up_to_two});
    assert_eq!(refused("/logs", body).await, validation(MOST));
    assert_eq!(
        refused("/before/_settings", two.clone()).await,
        validation(COPIES)
    );
    let template =
        |settings: &Value| json!({"index_patterns": ["l*"], "template": {"settings": settings}});
    let (kind, reason) = refused("/_index_template/t", template(&two)).await;
    assert_eq!(kind, "invalid_index_template_exception");
    assert_eq!(
        reason,
        format!("index_template [t] invalid, cause [{COPIES}]")
    );

    ok("/.system", json!({"settings": two})).await;
    ok("/before/_settings", up_to_two).await;
    ok("/before/_settings", three.clone()).await;
    ok("/_index_template/t", template(&three)).await;
    ok("/logs", json!({})).await;

    let off = json!({"transient": {(format!("{prefix}.balance")): null}});
    ok("/_cluster/settings", off).await;
    ok("/after", json!({})).await;
}
