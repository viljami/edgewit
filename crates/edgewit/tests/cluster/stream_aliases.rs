//! Aliases of a data stream in a cluster (ADR 0159): every node reads and writes through them, before and after a rollover.

use http::Method;
use serde_json::{Value, json};

use super::Cluster;

async fn ok(cluster: &Cluster, at: usize, request: &str, body: Option<&str>) -> Value {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    let method = Method::try_from(method).expect("a method");
    let (status, answer) = cluster.call(at, method, path, body).await;
    assert!(status.is_success(), "{request}: {status} {answer}");
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_uses_the_alias_of_a_stream() {
    let cluster = Cluster::start().await;
    let template = json!({"index_patterns": ["web"], "data_stream": {}, "template": {
        "settings": {"number_of_shards": 3},
    }});
    let template = template.to_string();
    ok(&cluster, 0, "PUT /_index_template/web", Some(&template)).await;
    ok(&cluster, 0, "PUT /_data_stream/web", None).await;
    let writes = Some(r#"{"is_write_index":true}"#);
    ok(&cluster, 1, "PUT /web/_alias/logs", writes).await;

    let document = r#"{"@timestamp":1}"#;
    for generation in 1..=2 {
        let backing = format!(".ds-web-{generation:06}");
        for at in 0..cluster.nodes.len() {
            cluster
                .wait(at, "/web", |shown| shown.get(&backing).is_some())
                .await;
            let written = ok(&cluster, at, "POST /logs/_doc", Some(document)).await;
            assert_eq!(written["_index"], backing.as_str());
            let lines = format!("{}\n{document}\n", json!({"create": {}})).repeat(5);
            let bulk = ok(&cluster, at, "POST /logs/_bulk", Some(&lines)).await;
            assert_eq!(bulk["errors"], false, "{bulk}");
            assert_eq!(bulk["items"][4]["create"]["_index"], backing.as_str());
        }
        ok(&cluster, 0, "POST /web/_refresh", None).await;
        let expected = generation * 6 * cluster.nodes.len();
        for at in 0..cluster.nodes.len() {
            let count = cluster.get(at, "/logs/_count").await;
            assert_eq!(count["count"], expected, "{count}");
        }
        if generation == 1 {
            ok(&cluster, 2, "POST /logs/_rollover", None).await;
        }
    }
    ok(&cluster, 2, "DELETE /web/_alias/logs", None).await;
    let (status, _) = cluster.call(1, Method::GET, "/logs/_count", None).await;
    assert_eq!(status, 404);
}
